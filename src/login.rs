// Garmin Connect's unofficial mobile SSO flow. Only fixed Garmin endpoints
// receive credentials. Never forward a password or service ticket on redirect.
use super::*;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    io::{IsTerminal, Write},
    os::unix::fs::OpenOptionsExt,
    time::Duration,
};

pub const SESSION: &str = "/data/session/garmin_tokens.json";
const SSO: &str = "https://sso.garmin.com";
const TOKEN: &str = "https://diauth.garmin.com/di-oauth2-service/oauth/token";
const SERVICE: &str = "https://mobile.integration.garmin.com/gcm/ios";
const CLIENT: &str = "GCM_IOS_DARK";
const DI: &str = "GARMIN_CONNECT_MOBILE_ANDROID_DI_2025Q2";
const GRANT: &str = "https://connectapi.garmin.com/di-oauth2-service/oauth/grant/service_ticket";
type LoginResult<T> = Result<T, StatusCode>;
const UPSTREAM: StatusCode = StatusCode::BAD_GATEWAY;

#[derive(Clone)]
pub struct Flow {
    http: reqwest::Client,
    method: String,
    sso: String,
    token: String,
    page: reqwest::Url,
}
pub enum Step {
    Code(Flow),
    Tokens(V),
}
pub fn nonce() -> LoginResult<String> {
    let mut bytes = [0u8; 24];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
async fn send(request: reqwest::RequestBuilder) -> LoginResult<reqwest::Response> {
    let response = request.send().await.map_err(|_| UPSTREAM)?;
    match response.status().as_u16() {
        429 | 427 => Err(StatusCode::TOO_MANY_REQUESTS),
        401 => Err(StatusCode::UNAUTHORIZED),
        200..=299 => Ok(response),
        _ => Err(UPSTREAM),
    }
}
impl Flow {
    pub fn new() -> LoginResult<Self> {
        let http = reqwest::Client::builder()
            .cookie_store(true)
            .timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("GarminDashboard/0.1")
            .build()
            .map_err(|_| UPSTREAM)?;
        Ok(Self {
            http,
            method: String::new(),
            sso: SSO.into(),
            token: TOKEN.into(),
            page: reqwest::Url::parse_with_params(
                &format!("{SSO}/mobile/sso/en_US/sign-in"),
                [("clientId", CLIENT), ("service", SERVICE)],
            )
            .map_err(|_| UPSTREAM)?,
        })
    }
    async fn prepare(&self) -> LoginResult<()> {
        send(
            self.http
                .get(self.page.clone())
                .header("Accept", "text/html"),
        )
        .await?;
        Ok(())
    }
    pub async fn begin(self, email: &str, password: &str) -> LoginResult<Step> {
        self.prepare().await?;
        self.submit(
            "login",
            json!({"username":email,"password":password,"rememberMe":true,"captchaToken":""}),
        )
        .await
    }
    pub async fn verify(self, code: &str) -> LoginResult<Step> {
        if code.trim().is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let data = json!({"mfaMethod":self.method,"mfaVerificationCode":code.trim(),"rememberMyBrowser":true,"reconsentList":[],"mfaSetup":false});
        self.submit("mfa/verifyCode", data).await
    }
    async fn submit(mut self, path: &str, payload: V) -> LoginResult<Step> {
        let request = self
            .http
            .post(format!("{}/mobile/api/{path}", self.sso))
            .query(&[
                ("clientId", CLIENT),
                ("locale", "en-US"),
                ("service", SERVICE),
            ])
            .header("Origin", &self.sso)
            .header("Referer", self.page.as_str())
            .header("Accept", "application/json")
            .json(&payload);
        drop(payload);
        let reply = send(request)
            .await?
            .json::<V>()
            .await
            .map_err(|_| UPSTREAM)?;
        let error = &reply["error"]["status-code"];
        if error == "429" || error == 429 {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        match reply["responseStatus"]["type"].as_str() {
            Some("MFA_REQUIRED") if path == "login" => {
                self.method = reply["customerMfaInfo"]["mfaLastMethodUsed"]
                    .as_str()
                    .unwrap_or("email")
                    .into();
                Ok(Step::Code(self))
            }
            Some("SUCCESSFUL") => {
                let ticket = reply["serviceTicketId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or(UPSTREAM)?;
                let response = send(self.http.post(&self.token).basic_auth(DI, Some("")).form(&[
                    ("client_id", DI),
                    ("grant_type", GRANT),
                    ("service_url", SERVICE),
                    ("service_ticket", ticket),
                ]))
                .await?;
                let data = response.json::<V>().await.map_err(|_| UPSTREAM)?;
                Ok(Step::Tokens(tokens(&data)?))
            }
            Some("CAPTCHA_REQUIRED") | None => Err(UPSTREAM),
            _ => Err(StatusCode::UNAUTHORIZED),
        }
    }
}
fn tokens(data: &V) -> LoginResult<V> {
    let required = |name: &str| {
        data[name]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or(UPSTREAM)
    };
    Ok(
        json!({"di_token":required("access_token")?,"di_refresh_token":required("refresh_token")?,"di_client_id":DI}),
    )
}
// First-run setup cannot replace an existing session. Only an explicit CLI
// login may replace it, and only after the new token pair has been obtained.
pub(crate) fn persist(path: &std::path::Path, value: &V, replace: bool) -> std::io::Result<()> {
    let tmp =
        path.with_extension(nonce().map_err(|_| std::io::Error::other("randomness unavailable"))?);
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        if replace {
            fs::rename(&tmp, path)
        } else {
            fs::hard_link(&tmp, path)
        }
    })();
    let _ = fs::remove_file(tmp);
    result
}
pub fn save(value: &V) -> LoginResult<()> {
    persist(SESSION.as_ref(), value, false).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            StatusCode::CONFLICT
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    })
}
pub async fn cli() -> Result<()> {
    ensure!(
        std::io::stdin().is_terminal(),
        "Run login from an interactive terminal"
    );
    let mut email = String::new();
    eprint!("Garmin email: ");
    std::io::stdin().read_line(&mut email)?;
    let password = rpassword::prompt_password("Garmin password: ")?;
    let result = Flow::new()
        .map_err(|_| anyhow::anyhow!("Login unavailable"))?
        .begin(email.trim(), &password)
        .await;
    drop(password);
    let result = match result.map_err(|s| anyhow::anyhow!("Garmin login failed ({s})"))? {
        Step::Code(flow) => flow
            .verify(&rpassword::prompt_password("Garmin verification code: ")?)
            .await
            .map_err(|s| anyhow::anyhow!("Garmin verification failed ({s})"))?,
        ok => ok,
    };
    let Step::Tokens(value) = result else {
        anyhow::bail!("Incomplete sign-in")
    };
    fs::create_dir_all("/data/session")?;
    persist(SESSION.as_ref(), &value, true)?;
    println!("Garmin login saved.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Form,
        http::HeaderMap,
        routing::{get, post},
    };
    #[tokio::test]
    #[ignore = "Contacts only the public sign-in page, no credentials"]
    async fn sign_in_page() {
        Flow::new().unwrap().prepare().await.unwrap();
    }
    #[tokio::test]
    async fn mfa_flow() {
        let server=Router::new()
        .route("/signin",get(||async{([("set-cookie","session=test; Path=/; HttpOnly")],"ok")}))
        .route("/mobile/api/login",post(|headers:HeaderMap,Json(data):Json<V>|async move{
            assert_eq!(headers["cookie"],"session=test");
            assert_eq!(data["username"],"demo@example.invalid");
            Json(json!({"responseStatus":{"type":"MFA_REQUIRED"},"customerMfaInfo":{"mfaLastMethodUsed":"sms"}}))
        }))
        .route("/mobile/api/mfa/verifyCode",post(|headers:HeaderMap,Json(data):Json<V>|async move{
            assert_eq!(headers["cookie"],"session=test");
            assert_eq!(data["mfaMethod"],"sms");
            assert!(data.get("password").is_none());
            if data["mfaVerificationCode"]!="000001" {return Json(json!({"responseStatus":{"type":"INVALID_CODE"}}))}
            Json(json!({"responseStatus":{"type":"SUCCESSFUL"},"serviceTicketId":"test-ticket"}))
        }))
        .route("/token",post(|Form(data):Form<HashMap<String,String>>|async move{
            assert_eq!(data["service_ticket"],"test-ticket");
            assert_eq!(data["service_url"],SERVICE);
            Json(json!({"access_token":"sample","refresh_token":"renew"}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
        let mut flow = Flow::new().unwrap();
        flow.page = format!("{base}/signin").parse().unwrap();
        flow.token = format!("{base}/token");
        flow.sso = base;
        let Step::Code(flow) = flow.begin("demo@example.invalid", "test").await.unwrap() else {
            panic!()
        };
        assert!(matches!(
            flow.clone().verify("bad").await,
            Err(StatusCode::UNAUTHORIZED)
        ));
        let Step::Tokens(auth) = flow.verify("000001").await.unwrap() else {
            panic!()
        };
        assert_eq!(
            auth,
            json!({"di_token":"sample","di_refresh_token":"renew","di_client_id":DI})
        );
        task.abort();
    }
    #[test]
    fn session_persistence() {
        use std::os::unix::fs::PermissionsExt;
        assert!(tokens(&json!({"access_token":"only"})).is_err());
        let path = std::env::temp_dir().join(nonce().unwrap());
        persist(&path, &json!(1), false).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(persist(&path, &json!(2), false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "1");
        persist(&path, &json!(3), true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "3");
        fs::remove_file(path).unwrap();
    }
}
