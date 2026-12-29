use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::Html,
    routing::get,
};
use chrono::Utc;
use serde_json::{Value as V, json};
use std::{collections::HashMap, fs, sync::Arc};
use tokio::sync::RwLock;
mod db;
mod garmin;
mod setup;
#[derive(Clone)]
struct App {
    http: reqwest::Client,
    db: Arc<breaktest_db::Database>,
    schema: Arc<V>,
    settings: tokio::sync::watch::Sender<setup::Settings>,
    setup: Arc<tokio::sync::Mutex<setup::Setup>>,
    status: Arc<RwLock<V>>,
}
async fn api(
    State(a): State<App>,
    Path(group): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<V>, StatusCode> {
    let names: &[&str] = match group.as_str() {
        "overview" => &[
            "dailystats",
            "sleepsummary",
            "activitysummary",
            "fitnessage",
            "vo2_max",
            "racepredictions",
            "bodycomposition",
            "supplement",
        ],
        "day" => &[
            "heartrateintraday",
            "stepsintraday",
            "stressintraday",
            "bodybatteryintraday",
            "breathingrateintraday",
            "hrv_intraday",
            "sleepintraday",
        ],
        "activities" => &["activitysummary"],
        "track" => &["activitygps", "activitylap"],
        _ => return Err(StatusCode::NOT_FOUND),
    };
    let now = Utc::now().timestamp_millis();
    let num = |key: &str, default: i64| {
        q.get(key)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(default)
    };
    let end = num("end", now + 1).clamp(1, now + 86400000);
    let start = num("start", end - 86400000).max(0);
    let limit = match group.as_str() {
        "activities" => 100_000,
        "overview" => 3660,
        "day" => 3,
        _ => 1,
    };
    if end <= start || end - start > limit * 86400000 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut status = a.status.read().await.clone();
    status["paused"] = json!(!a.settings.borrow().polling);
    let mut out = json!({"status":status});
    for name in names {
        let cols = a.cols(name);
        let rows = a
            .read(name, start * 1000000, end * 1000000)
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let mut list = vec![];
        for ((ts, id), row) in db::latest(rows, cols) {
            if group == "track" && Some(&id) != q.get("id") {
                continue;
            }
            if *name == "supplement" && id != "training" {
                continue;
            }
            let mut item = json!({"t":ts/1000000});
            for (c, v) in cols.iter().zip(row).skip(1) {
                let k = c[0].as_str().unwrap();
                if k == "extra"
                    && let Some(o) = v.as_object()
                {
                    for (field, num) in o {
                        if num.is_number() {
                            item[field] = num.clone()
                        }
                    }
                }
                if !v.is_null()
                    && !matches!(
                        k,
                        "extra"
                            | "revision"
                            | "database_name"
                            | "device"
                            | "activityselector"
                            | "description"
                            | "device_id"
                            | "locationname"
                    )
                {
                    item[k] = v
                }
            }
            if group == "activities" {
                item.as_object_mut().unwrap().retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "t" | "activityid"
                            | "activityname"
                            | "activitytype"
                            | "distance"
                            | "elapsedduration"
                            | "averagespeed"
                            | "averagehr"
                            | "maxhr"
                            | "calories"
                            | "hrtimeinzone_1"
                            | "hrtimeinzone_2"
                            | "hrtimeinzone_3"
                            | "hrtimeinzone_4"
                            | "hrtimeinzone_5"
                            | "elevationgain"
                            | "lapcount"
                            | "duration"
                    )
                });
            }
            list.push(item)
        }
        out[*name] = json!(list);
    }
    if group == "track"
        && out["activitygps"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["heartrate"].is_number()))
        && let Some(id) = q.get("id").and_then(|id| id.parse::<u64>().ok())
        && let Ok(limits) = garmin::zone_limits(&a, id).await
    {
        out["zoneLimits"] = json!(limits);
    }
    Ok(Json(out))
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let root = std::path::Path::new("/data/db");
    fs::create_dir_all("/data/session")?;
    let db =
        breaktest_db::Database::open(root, String::new(), false).map_err(anyhow::Error::msg)?;
    let app = App {
        http: reqwest::Client::builder()
            .user_agent("GarminDashboard/0.1")
            .timeout(std::time::Duration::from_secs(40))
            .build()?,
        schema: Arc::new(serde_json::from_slice(&fs::read("schema.json")?)?),
        db: Arc::new(db),
        settings: tokio::sync::watch::channel(setup::Settings::load()?).0,
        setup: Default::default(),
        status: Default::default(),
    };
    if !root.join(".datasets/dataset-garmin").try_exists()? {
        app.post("create", (*app.schema).clone()).await?;
    }
    app.post("status", json!({})).await?;
    if let Some(date) = std::env::var_os("RESTORE_LAPS_DATE") {
        return garmin::restore_laps(&app, &date.to_string_lossy()).await;
    }
    tokio::spawn(garmin::run(app.clone()));
    let shutdown = app.clone();
    let router = Router::new()
        .route(
            "/",
            get(|| async { Html(fs::read_to_string("index.html").unwrap_or_default()) }),
        )
        .route(
            "/map.js",
            get(|| async {
                fs::read("assets/map.js")
                    .map(|bytes| {
                        (
                            [
                                ("content-type", "text/javascript"),
                                ("cache-control", "public, max-age=86400"),
                            ],
                            bytes,
                        )
                    })
                    .map_err(|_| StatusCode::NOT_FOUND)
            }),
        )
        .route(
            "/map-license",
            get(|| async { fs::read_to_string("assets/LICENSE.txt").unwrap_or_default() }),
        )
        .route(
            "/connection",
            get(setup::connection)
                .post(setup::connect)
                .put(setup::configure)
                .layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/health", get(|| async { "ok" }))
        .route("/api/{group}", get(api))
        .with_state(app)
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(axum::middleware::map_response(
            |mut r: axum::response::Response| async move {
                r.headers_mut()
                    .insert("x-frame-options", "DENY".parse().unwrap());
                if !r.headers().contains_key("cache-control") {
                    r.headers_mut()
                        .insert("cache-control", "private, no-store".parse().unwrap());
                }
                r
            },
        ));
    axum::serve(tokio::net::TcpListener::bind("0.0.0.0:8080").await?, router)
        .with_graceful_shutdown(async {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
            tokio::select! {_ = term.recv()=>{},_ = tokio::signal::ctrl_c()=>{}}
        })
        .await?;
    shutdown.post("flush", json!({})).await?;
    Ok(())
}
