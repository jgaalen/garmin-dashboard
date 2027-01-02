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
mod access;
mod ai;
mod db;
mod garmin;
mod import;
mod login;
mod performance;
mod setup;
#[derive(Clone)]
struct App {
    performance: performance::Cache,
    importing: Arc<tokio::sync::Mutex<()>>,
    ai: Arc<ai::Assistant>,
    history: Arc<tokio::sync::Mutex<Option<garmin::history::Job>>>,
    wake: Arc<tokio::sync::Notify>,
    access: Arc<tokio::sync::Mutex<access::Access>>,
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
    if group == "track"
        && let Some(id) = q.get("id").filter(|s| s.starts_with("guest-")).cloned()
    {
        return tokio::task::spawn_blocking(move || import::guest(&id))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map(Json)
            .ok_or(StatusCode::NOT_FOUND);
    }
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
        "activities" if q.contains_key("predictions") => &["activitysummary","racepredictions"],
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
        "overview" => 36502,
        "day" => 3,
        _ => 1,
    };
    if end <= start || end - start > limit * 86400000 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut status = a.status.read().await.clone();
    status["paused"] = json!(!a.settings.borrow().polling);
    status["interval"] = json!(a.settings.borrow().interval);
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
                        if num.is_number()
                            || (*name == "activitylap" && field == "lengths" && num.is_array())
                            || (matches!(*name, "activitylap" | "activitysummary")
                                && field == "swimStroke"
                                && num.is_string())
                        {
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
            if group == "activities" && *name == "activitysummary" {
                item.as_object_mut().unwrap().retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "t" | "activityid"
                            | "activityname"
                            | "activitytype"
                            | "distance"
                            | "elapsedduration"
                            | "averagespeed"
                            | "averageSWOLF"
                            | "averageSwimCadence"
                            | "swimStroke"
                            | "totalNumberOfStrokes"
                            | "numberOfActiveLengths"
                            | "poolLength"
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
    if group == "overview" && q.get("sleep").is_some_and(|s| s == "1") {
        // Fetch only the five-minute HRV series, in bounded batches even for All.
        let nights = out["sleepsummary"].as_array_mut().unwrap();
        let cols = a.cols("hrv_intraday");
        let value = db::ix(cols, "hrvvalue").ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        for chunk in nights.chunks_mut(90) {
            let from = chunk.iter().map(sleep_start).min().unwrap();
            let until = chunk.last().unwrap()["t"].as_i64().unwrap() + 1;
            let rows = a
                .read("hrv_intraday", from * 1000000, until * 1000000)
                .await
                .map_err(|_| StatusCode::BAD_GATEWAY)?;
            let samples: Vec<_> = db::latest(rows, cols)
                .into_iter()
                .filter_map(|((t, _), row)| Some((t / 1000000, row[value].as_f64()?)))
                .collect();
            for night in chunk {
                add_peak(night, &samples);
            }
        }
    }
    if group == "track"
        && !q.contains_key("local")
        && out["activitygps"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["heartrate"].is_number()))
        && let Some(id) = q.get("id").and_then(|id| id.parse::<u64>().ok())
        && let Ok(limits) = garmin::zone_limits(&a, id).await
    {
        out["zoneLimits"] = json!(limits);
    }
    if group == "activities" && q.contains_key("guests") {
        let list = out["activitysummary"].as_array_mut().unwrap();
        list.extend(
            tokio::task::spawn_blocking(import::guests)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        );
        list.sort_by_key(|r| r["t"].as_i64().unwrap_or_default());
    }
    Ok(Json(out))
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("login") {
        return login::cli().await;
    }
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(3))
            .build()?
            .get("http://127.0.0.1:8080/health")
            .send()
            .await?;
        ensure!(
            response.status().is_success() && response.text().await? == "ok",
            "dashboard unavailable"
        );
        return Ok(());
    }
    let root = std::path::Path::new("/data/db");
    fs::create_dir_all("/data/session")?;
    let db =
        breaktest_db::Database::open(root, String::new(), false).map_err(anyhow::Error::msg)?;
    let app = App {
        performance: Default::default(),
        importing: Default::default(),
        ai: Arc::new(ai::Assistant::load()?),
        history: Arc::new(tokio::sync::Mutex::new(garmin::history::load()?)),
        wake: Default::default(),
        http: reqwest::Client::builder()
            .user_agent("GarminDashboard/0.1")
            .timeout(std::time::Duration::from_secs(40))
            .build()?,
        schema: Arc::new(serde_json::from_slice(&fs::read("schema.json")?)?),
        db: Arc::new(db),
        settings: tokio::sync::watch::channel(setup::Settings::load()?).0,
        access: Arc::new(tokio::sync::Mutex::new(access::Access::load()?)),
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
            "/insights.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    include_str!("insights.js"),
                )
            }),
        )
        .route(
            "/performance.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    include_str!("performance.js"),
                )
            }),
        )
        .route(
            "/api/import-fit",
            axum::routing::post(import::upload)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/performance", get(performance::api))
        .route(
            "/swim.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    include_str!("swim.js"),
                )
            }),
        )
        .route(
            "/chat-markdown.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    concat!(
                        include_str!("ai/vendor/marked.min.js"),
                        "\n;\n",
                        include_str!("ai/vendor/purify.min.js"),
                        "\n"
                    ),
                )
            }),
        )
        .route(
            "/chat-licenses",
            get(|| async {
                concat!(
                    include_str!("ai/vendor/marked-LICENSE.md"),
                    "\n",
                    include_str!("ai/vendor/dompurify-LICENSE")
                )
            }),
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
        .route(
            "/history",
            axum::routing::post(garmin::history::command)
                .layer(axum::extract::DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/ai",
            get(ai::status)
                .post(ai::configure)
                .layer(axum::extract::DefaultBodyLimit::max(8192)),
        )
        .route(
            "/api/ai/chat",
            axum::routing::post(ai::chat).layer(axum::extract::DefaultBodyLimit::max(65536)),
        )
        .route("/api/{group}", get(api))
        .route_layer(axum::middleware::from_fn_with_state(
            app.clone(),
            access::guard,
        ))
        .route(
            "/access",
            axum::routing::post(access::change).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/mcp",
            axum::routing::post(ai::mcp).layer(axum::extract::DefaultBodyLimit::max(32768)),
        )
        .route("/health", get(|| async { "ok" }))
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

fn sleep_start(night: &V) -> i64 {
    let seconds = |key: &str| night[key].as_f64().unwrap_or_default().max(0.);
    night["t"].as_i64().unwrap()
        - ((seconds("sleeptimeseconds") + seconds("awakesleepseconds")) * 1000.) as i64
}

fn add_peak(night: &mut V, samples: &[(i64, f64)]) {
    let start = sleep_start(night);
    let end = night["t"].as_i64().unwrap();
    let first = samples.partition_point(|(t, _)| *t < start);
    if let Some(peak) = samples[first..]
        .iter()
        .take_while(|(t, _)| *t <= end)
        .map(|(_, v)| *v)
        .filter(|v| *v > 0.)
        .reduce(f64::max)
    {
        night["peakhrv"] = json!(peak);
    }
}

#[test]
fn peak_includes_awake_time_and_excludes_other_nights() {
    let mut night = json!({"t":600000,"sleeptimeseconds":300,"awakesleepseconds":60});
    add_peak(
        &mut night,
        &[(239999, 140.), (240000, 87.), (600000, 43.), (600001, 120.)],
    );
    assert_eq!(night["peakhrv"], 87.);
    let mut missing = json!({"t":600000,"sleeptimeseconds":300});
    add_peak(&mut missing, &[(400000, -1.), (600001, 120.)]);
    assert!(missing.get("peakhrv").is_none());
}
