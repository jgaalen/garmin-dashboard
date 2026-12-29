use super::*;
use axum::{
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use ring::{
    aead, digest,
    rand::{SecureRandom, SystemRandom},
};
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore};
mod provider;
mod tools;

const SETTINGS: &str = "/data/session/assistant.json";
const SECRET: &str = "/data/session/assistant.secret";
pub struct Assistant {
    settings: Mutex<V>,
    limit: Semaphore,
    client: reqwest::Client,
}
impl Assistant {
    pub fn load() -> Result<Self> {
        let settings = if std::path::Path::new(SETTINGS).exists() {
            serde_json::from_slice(&fs::read(SETTINGS)?)?
        } else {
            json!({})
        };
        Ok(Self {
            settings: Mutex::new(settings),
            limit: Semaphore::new(3),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(75))
                .build()?,
        })
    }
}
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| anyhow::anyhow!("randomness unavailable"))?;
    Ok(b)
}
fn cipher(create: bool) -> Result<aead::LessSafeKey> {
    if create && !std::path::Path::new(SECRET).exists() {
        login::persist(SECRET.as_ref(), &json!(random::<32>()?), false)?;
    }
    let bytes: [u8; 32] = serde_json::from_slice(&fs::read(SECRET)?)?;
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
            .map_err(|_| anyhow::anyhow!("invalid key"))?,
    ))
}
fn seal(key: &str, endpoint: &str) -> Result<V> {
    let nonce = random::<12>()?;
    let mut data = key.as_bytes().to_vec();
    cipher(true)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(endpoint.as_bytes()),
            &mut data,
        )
        .map_err(|_| anyhow::anyhow!("cannot store key"))?;
    Ok(json!({"nonce":nonce,"data":data}))
}
fn unseal(v: &V, endpoint: &str) -> Result<String> {
    let nonce: [u8; 12] = serde_json::from_value(v["nonce"].clone())?;
    let mut data: Vec<u8> = serde_json::from_value(v["data"].clone())?;
    let text = cipher(false)?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(endpoint.as_bytes()),
            &mut data,
        )
        .map_err(|_| anyhow::anyhow!("key unavailable"))?;
    Ok(String::from_utf8(text.to_owned())?)
}
fn hash(token: &str) -> String {
    digest::digest(&digest::SHA256, token.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn public(v: &V) -> V {
    let c = &v["chat"];
    json!({"enabled":c.is_object(),"provider":c["provider"],"model":c["model"],"effort":c["effort"],"fast":c["fast"],"base":c["base"],"mcp":v["expires"].as_i64().unwrap_or_default()>Utc::now().timestamp(),"expires":v["expires"],"endpoints":provider::allowed()})
}
pub async fn status(State(app): State<App>) -> Json<V> {
    Json(public(&*app.ai.settings.lock().await))
}
type Reply = Result<Json<V>, (StatusCode, Json<V>)>;
fn fail(message: &str) -> (StatusCode, Json<V>) {
    (StatusCode::BAD_REQUEST, Json(json!({"error":message})))
}
pub async fn configure(State(app): State<App>, headers: HeaderMap, Json(body): Json<V>) -> Reply {
    setup::same_origin(&headers).map_err(|_| fail("Request refused"))?;
    let _permit = app
        .ai
        .limit
        .try_acquire()
        .map_err(|_| fail("Busy, try again shortly."))?;
    let action = body["action"].as_str().unwrap_or_default();
    let mut chat = None;
    if action == "test" {
        let saved = app.ai.settings.lock().await.clone();
        if !saved["chat"].is_object() {
            return Err(fail("No configured provider."));
        }
        provider::test(&app, &saved["chat"])
            .await
            .map_err(|e| fail(&e.to_string()))?;
        return Ok(Json(public(&*app.ai.settings.lock().await)));
    }
    if action == "models" {
        let old = app.ai.settings.lock().await["chat"].clone();
        let cfg = provider::config(&body, &old).map_err(|e| fail(&e.to_string()))?;
        return Ok(Json(match provider::models(&app, &cfg).await {
            Ok(ids) => json!({"models":ids}),
            Err(e) => json!({"models":[],"warning":e.to_string()}),
        }));
    }
    if action == "save" {
        let old = app.ai.settings.lock().await["chat"].clone();
        let cfg = provider::config(&body, &old).map_err(|e| fail(&e.to_string()))?;
        provider::test(&app, &cfg)
            .await
            .map_err(|e| fail(&e.to_string()))?;
        chat = Some(cfg);
    }
    let mut state = app.ai.settings.lock().await;
    let mut next = state.clone();
    let mut token = None;
    match action {
        "save" => next["chat"] = chat.unwrap(),
        "disable" => next["chat"] = V::Null,
        "issue" => {
            let t = login::nonce().map_err(|_| fail("Token generation failed"))?;
            next["hash"] = json!(hash(&t));
            next["expires"] = json!(Utc::now().timestamp() + 90 * 86400);
            token = Some(t)
        }
        "revoke" => {
            next["hash"] = V::Null;
            next["expires"] = V::Null
        }
        _ => return Err(fail("Unsupported action")),
    }
    login::persist(SETTINGS.as_ref(), &next, true)
        .map_err(|_| fail("Unable to save AI configuration."))?;
    *state = next;
    let mut result = public(&state);
    if let Some(t) = token {
        result["token"] = json!(t);
    }
    Ok(Json(result))
}
pub async fn chat(State(app): State<App>, headers: HeaderMap, Json(body): Json<V>) -> Reply {
    setup::same_origin(&headers).map_err(|_| fail("Request refused"))?;
    let _permit = app
        .ai
        .limit
        .try_acquire()
        .map_err(|_| fail("Busy, try again shortly."))?;
    let cfg = app.ai.settings.lock().await["chat"].clone();
    if !cfg.is_object() {
        return Err(fail("Enable chat in Config → AI."));
    }
    let reply = tokio::time::timeout(Duration::from_secs(180), provider::turn(&app, &cfg, &body))
        .await
        .map_err(|_| fail("The provider timed out."))?
        .map_err(|e| fail(&e.to_string()))?;
    Ok(reply)
}
fn rpc_error(id: &V, code: i64, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}
pub async fn mcp(State(app): State<App>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    // External clients authenticate with a dedicated token, never a dashboard cookie.
    if headers.contains_key("origin") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(token) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return unauthorized();
    };
    {
        let s = app.ai.settings.lock().await;
        if s["expires"].as_i64().unwrap_or_default() <= Utc::now().timestamp()
            || s["hash"] != hash(token)
        {
            return unauthorized();
        }
    }
    let Ok(msg) = serde_json::from_slice::<V>(&body) else {
        return rpc_error(&V::Null, -32700, "Invalid JSON");
    };
    let id = &msg["id"];
    if msg["jsonrpc"] != "2.0" || !msg["method"].is_string() {
        return rpc_error(&V::Null, -32600, "Invalid request");
    }
    let method = msg["method"].as_str().unwrap();
    if msg.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let p = &msg["params"];
    let result = match method {
        "initialize" => {
            let version = p["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2025-03-26" | "2025-06-18"))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"Garmin Dashboard","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools::definitions()}),
        "tools/call" => {
            let Ok(_permit) = app.ai.limit.try_acquire() else {
                return StatusCode::TOO_MANY_REQUESTS.into_response();
            };
            let args = p.get("arguments").cloned().unwrap_or(json!({}));
            match tools::call(&app, p["name"].as_str().unwrap_or_default(), &args).await {
                Ok(v) => {
                    json!({"content":[{"type":"text","text":v.to_string()}],"structuredContent":v,"isError":false})
                }
                Err(e) => json!({"content":[{"type":"text","text":e.to_string()}],"isError":true}),
            }
        }
        _ => return rpc_error(id, -32601, "Unsupported method"),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [("www-authenticate", "Bearer realm=\"Garmin Dashboard\"")],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_hides_credentials() {
        let status = public(
            &json!({"hash":"private","chat":{"provider":"openai","secret":"private","model":"test"}}),
        );
        assert!(!status.to_string().contains("private"));
        assert_eq!(status["enabled"], true);
        assert_eq!(status["mcp"], false);
    }
    #[test]
    fn provider_key_is_never_reused_across_endpoints() {
        let old = json!({"provider":"compatible","base":"http://localhost:1133","secret":{"data":"private"}});
        assert!(provider::config(&json!({"provider":"openai","model":"test"}), &old).is_err());
        assert!(
            provider::config(
                &json!({"provider":"compatible","base":"http://untrusted.invalid","model":"test"}),
                &old
            )
            .is_err()
        );
    }
}
