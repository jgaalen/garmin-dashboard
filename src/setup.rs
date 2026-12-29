use super::*;
use axum::http::HeaderMap;
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, process::Command};

const SESSION: &str = "/data/session/garmin_tokens.json";
#[derive(Default)]
pub struct Setup {
    pending: Option<(String, V, Instant)>,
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
                history: 14,
                interval: 5,
            });
        }
        Self::parse(&serde_json::from_slice(&fs::read(CONFIG)?)?)
    }
    fn parse(value: &V) -> Result<Self> {
        let history = value["history"]
            .as_u64()
            .filter(|n| (1..=3650).contains(n))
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
    Json(
        json!({"protected":protected,"interval":settings.interval,"connected":std::path::Path::new(SESSION).is_file(),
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

async fn helper(input: V) -> Result<V> {
    let mut child = Command::new("python")
        .args(["/app/login.py", "--web"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().context("missing input")?;
    stdin.write_all(&serde_json::to_vec(&input)?).await?;
    drop(stdin);
    let output = child.wait_with_output().await?;
    ensure!(output.status.success(), "login failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

pub async fn connect(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<Json<V>, StatusCode> {
    same_origin(&headers)?;
    let mut setup = app.setup.try_lock().map_err(|_| StatusCode::CONFLICT)?;
    if std::path::Path::new(SESSION).exists() {
        return Err(StatusCode::CONFLICT);
    }
    setup
        .attempts
        .retain(|t| t.elapsed() < Duration::from_secs(300));
    if setup.attempts.len() >= 8 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let input = if let Some(code) = body["code"].as_str() {
        let Some((id, state, started)) = &setup.pending else {
            return Err(StatusCode::GONE);
        };
        if started.elapsed() > Duration::from_secs(300)
            || body["challenge"].as_str() != Some(id.as_str())
        {
            return Err(StatusCode::GONE);
        }
        json!({"code":code,"state":state})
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
        json!({"email":email,"password":password})
    };
    setup.attempts.push(Instant::now());
    let result = tokio::time::timeout(Duration::from_secs(80), helper(input))
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    if let Some(id) = result["challenge"].as_str() {
        setup.pending = Some((id.to_string(), result["state"].clone(), Instant::now()));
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
        return Ok(Json(json!({"challenge":id})));
    }
    if result["ok"] == true {
        setup.pending = None;
        return Ok(Json(json!({"connected":true})));
    }
    Err(if result["limited"] == true {
        StatusCode::TOO_MANY_REQUESTS
    } else {
        StatusCode::UNAUTHORIZED
    })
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
