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

pub async fn connection(State(app): State<App>) -> Json<V> {
    Json(json!({"connected":std::path::Path::new(SESSION).is_file(),
        "polling":std::env::var("GARMIN_POLL").as_deref()!=Ok("off"),
        "status":app.status.read().await.clone()}))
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
    if headers.get("x-garmin-setup").and_then(|v| v.to_str().ok()) != Some("1")
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin")
    {
        return Err(StatusCode::FORBIDDEN);
    }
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
