use super::*;
use axum::http::HeaderMap;
use std::time::{Duration, Instant};
use tokio::process::Command;

use crate::login::{self, Flow, SESSION, Step};
#[derive(Default)]
pub struct Setup {
    pending: Option<(String, Flow, Instant)>,
    attempts: Vec<Instant>,
}

const CONFIG: &str = "/data/session/sync.json";

#[derive(Clone, Copy, PartialEq)]
pub struct Settings {
    pub polling: bool,
    pub history: u64,
    pub interval: u64,
}
impl Settings {
    pub fn load() -> Result<Self> {
        if !std::path::Path::new(CONFIG).try_exists()? {
            return Ok(Self {
                polling: true,
                history: 0,
                interval: 5,
            });
        }
        Self::parse(&serde_json::from_slice(&fs::read(CONFIG)?)?)
    }
    fn parse(value: &V) -> Result<Self> {
        let history = value["history"]
            .as_u64()
            .filter(|n| *n <= 36500)
            .context("invalid history")?;
        let polling = value["polling"].as_bool().context("missing polling")?;
        let interval = match value.get("interval") {
            None => 5,
            Some(v) => v
                .as_u64()
                .filter(|n| (5..=1440).contains(n))
                .context("invalid interval")?,
        };
        Ok(Self {
            polling,
            history,
            interval,
        })
    }
}
async fn storage_bytes() -> Option<u64> {
    let output = Command::new("du")
        .args(["-sk", "/data/db"])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    std::str::from_utf8(&output.stdout)
        .ok()?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

pub async fn connection(
    State(app): State<App>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<V> {
    let bytes = if q.contains_key("storage") {
        storage_bytes().await
    } else {
        None
    };
    let settings = *app.settings.borrow();
    let protected = app.access.lock().await.enabled();
    let personal = garmin::personal::saved();
    let mobile = std::path::Path::new(SESSION).is_file();
    let expires = if personal {
        garmin::personal::active()
            .ok()
            .and_then(|v| v["expires"].as_str().map(str::to_owned))
    } else {
        None
    };
    let progress = garmin::history::report(&app).await;
    Json(
        json!({"progress":progress,"protected":protected,"interval":settings.interval,"connected":mobile||personal,"personal":personal,"mobile":mobile,"expires":expires,
        "polling":settings.polling,"history":settings.history,"storageBytes":bytes,
        "imported":std::path::Path::new("/data/session/checkpoint").exists(),
        "status":app.status.read().await.clone()}),
    )
}
pub async fn configure(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<StatusCode, StatusCode> {
    same_origin(&headers)?;
    let _guard = app.setup.lock().await;
    let settings = Settings::parse(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    if settings.history != app.settings.borrow().history
        && std::path::Path::new("/data/session/checkpoint").exists()
    {
        return Err(StatusCode::CONFLICT);
    }
    let temp = format!("{CONFIG}.tmp");
    fs::write(
        &temp,
        json!({"history":settings.history,"polling":settings.polling,"interval":settings.interval})
            .to_string(),
    )
    .and_then(|_| fs::rename(temp, CONFIG))
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if *app.settings.borrow() != settings {
        app.settings.send_replace(settings);
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn connect(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<Json<V>, StatusCode> {
    same_origin(&headers)?;
    let mut setup = app.setup.try_lock().map_err(|_| StatusCode::CONFLICT)?;

    setup
        .attempts
        .retain(|t| t.elapsed() < Duration::from_secs(300));
    if setup.attempts.len() >= 8 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    if body.get("apiKey").is_some() || body.get("action").is_some() {
        setup.attempts.push(Instant::now());
        let result = tokio::time::timeout(
            Duration::from_secs(180),
            garmin::personal::action(&app, &body),
        )
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?;
        if result.is_ok() {
            setup.pending = None;
        }
        return result;
    }
    if std::path::Path::new(SESSION).exists() || garmin::personal::saved() {
        return Err(StatusCode::CONFLICT);
    }
    let login = async {
        if let Some(code) = body["code"].as_str() {
            let Some((id, state, started)) = &setup.pending else {
                return Err(StatusCode::GONE);
            };
            if started.elapsed() > Duration::from_secs(300)
                || body["challenge"].as_str() != Some(id.as_str())
            {
                return Err(StatusCode::GONE);
            }
            let flow = state.clone();
            setup.attempts.push(Instant::now());
            flow.verify(code).await
        } else {
            let email = body["email"]
                .as_str()
                .filter(|s| s.contains('@'))
                .ok_or(StatusCode::BAD_REQUEST)?;
            let password = body["password"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(StatusCode::BAD_REQUEST)?;
            setup.pending = None;
            setup.attempts.push(Instant::now());
            Flow::new()?.begin(email, password).await
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(80), login)
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)??;
    match result {
        Step::Code(flow) => {
            let id = login::nonce()?;
            setup.pending = Some((id.clone(), flow, Instant::now()));
            let app = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(301)).await;
                let mut s = app.setup.lock().await;
                if s.pending
                    .as_ref()
                    .is_some_and(|(_, _, t)| t.elapsed() >= Duration::from_secs(300))
                {
                    s.pending = None;
                }
            });
            Ok(Json(json!({"challenge":id})))
        }
        Step::Tokens(value) => {
            login::save(&value)?;
            setup.pending = None;
            Ok(Json(json!({"connected":true})))
        }
    }
}

pub fn same_origin(headers: &HeaderMap) -> Result<(), StatusCode> {
    if headers.get("x-garmin-setup").and_then(|v| v.to_str().ok()) != Some("1")
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin")
    {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

#[test]
fn polling_limits_and_legacy_settings() {
    let mut settings = json!({"history":14,"polling":true});
    assert_eq!(Settings::parse(&settings).unwrap().interval, 5);
    for value in [4, 5, 17, 1440, 1441] {
        settings["interval"] = json!(value);
        assert_eq!(
            Settings::parse(&settings).is_ok(),
            (5..=1440).contains(&value)
        );
    }
}
