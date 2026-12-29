use super::*;
use axum::{
    extract::Request,
    http::HeaderMap,
    middleware::Next,
    response::{IntoResponse, Response},
};
use ring::{
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::Write,
    num::NonZeroU32,
    os::unix::fs::OpenOptionsExt,
    time::{Duration, Instant},
};

const FILE: &str = "/data/session/dashboard.key";
const TTL: u64 = 86400;
#[derive(Default)]
pub struct Access {
    verifier: Option<[u8; 48]>,
    sessions: HashMap<String, Instant>,
    attempts: Vec<Instant>,
}
impl Access {
    pub fn load() -> Result<Self> {
        let mut state = Self::default();
        if std::path::Path::new(FILE).try_exists()? {
            state.verifier = Some(
                fs::read(FILE)?
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("invalid dashboard key file"))?,
            );
        }
        Ok(state)
    }
    pub fn enabled(&self) -> bool {
        self.verifier.is_some()
    }
    fn authorized(&self, h: &HeaderMap) -> bool {
        !self.enabled()
            || self
                .sessions
                .get(cookie(h))
                .is_some_and(|t| t.elapsed().as_secs() < TTL)
    }
}
fn cookie(h: &HeaderMap) -> &str {
    h.get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .find_map(|s| s.trim().strip_prefix("garmin_session="))
        .unwrap_or_default()
}
pub async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    if !app.access.lock().await.authorized(req.headers()) {
        if req.uri().path() == "/" {
            return Html(include_str!("unlock.html")).into_response();
        }
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}
pub async fn change(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<Response, StatusCode> {
    setup::same_origin(&headers)?;
    let mut access = app.access.lock().await;
    let action = body["action"].as_str().unwrap_or_default();
    let key = body["key"].as_str().unwrap_or_default().as_bytes().to_vec();
    let err = StatusCode::INTERNAL_SERVER_ERROR;
    let mut token = String::new();
    if action == "logout" {
        access.sessions.remove(cookie(&headers));
    } else {
        let iterations = NonZeroU32::new(600_000).unwrap();
        let algorithm = pbkdf2::PBKDF2_HMAC_SHA256;
        if let Some(record) = access.verifier {
            if action != "unlock" && !(action == "disable" && access.authorized(&headers)) {
                return Err(StatusCode::FORBIDDEN);
            }
            access
                .attempts
                .retain(|t| t.elapsed() < Duration::from_secs(60));
            if access.attempts.len() >= 8 {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            access.attempts.push(Instant::now());
            if !tokio::task::spawn_blocking(move || {
                pbkdf2::verify(algorithm, iterations, &record[..16], &key, &record[16..]).is_ok()
            })
            .await
            .map_err(|_| err)?
            {
                return Err(StatusCode::UNAUTHORIZED);
            }
            access.attempts.clear();
            if action == "disable" {
                fs::remove_file(FILE).map_err(|_| err)?;
                access.verifier = None;
                access.sessions.clear();
            }
        } else {
            if action != "enable"
                || body["key"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .count()
                    < 12
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            let mut record = [0u8; 48];
            SystemRandom::new()
                .fill(&mut record[..16])
                .map_err(|_| err)?;
            let record = tokio::task::spawn_blocking(move || {
                let (salt, hash) = record.split_at_mut(16);
                pbkdf2::derive(algorithm, iterations, salt, &key, hash);
                record
            })
            .await
            .map_err(|_| err)?;
            let temp = format!("{FILE}.tmp");
            let mut file = fs::OpenOptions::new()
                .mode(0o600)
                .create(true)
                .write(true)
                .truncate(true)
                .open(&temp)
                .map_err(|_| err)?;
            file.write_all(&record)
                .and_then(|_| file.sync_all())
                .and_then(|_| fs::rename(temp, FILE))
                .map_err(|_| err)?;
            access.verifier = Some(record);
        }
        if access.enabled() {
            let mut bytes = [0u8; 32];
            SystemRandom::new().fill(&mut bytes).map_err(|_| err)?;
            token = bytes.iter().map(|b| format!("{b:02x}")).collect();
            access.sessions.retain(|_, t| t.elapsed().as_secs() < TTL);
            access.sessions.insert(token.clone(), Instant::now());
        }
    }
    let age = if token.is_empty() { 0 } else { TTL };
    let secure = if headers
        .get("origin")
        .is_some_and(|h| h.as_bytes().starts_with(b"https://"))
    {
        "; Secure"
    } else {
        ""
    };
    Ok((
        StatusCode::NO_CONTENT,
        [(
            "set-cookie",
            format!(
                "garmin_session={token}; Path=/; Max-Age={age}; SameSite=Strict; HttpOnly{secure}"
            ),
        )],
    )
        .into_response())
}

#[test]
fn protected_session_requires_unexpired_cookie() {
    let mut access = Access::default();
    let mut headers = HeaderMap::new();
    assert!(access.authorized(&headers));
    access.verifier = Some([0; 48]);
    assert!(!access.authorized(&headers));
    headers.insert("cookie", "other=1; garmin_session=test".parse().unwrap());
    assert!(!access.authorized(&headers));
    access.sessions.insert("test".into(), Instant::now());
    assert!(access.authorized(&headers));
    access
        .sessions
        .insert("test".into(), Instant::now() - Duration::from_secs(TTL + 1));
    assert!(!access.authorized(&headers));
}
