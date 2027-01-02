pub(crate) mod history;
pub(crate) mod personal;
mod swim;
use super::*;
use chrono_tz::Europe::Amsterdam;
use db::*;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
const FILE: &str = "/data/session/garmin_tokens.json";
const LAST: &str = "/data/session/last-check.json";
const RETRY: &str = "/data/session/retry-after";
fn cooldown() -> i64 {
    fs::read_to_string(RETRY)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}
fn check_limit(response: reqwest::Response) -> Result<reqwest::Response> {
    if response.status().as_u16() == 429 {
        let now = Utc::now().timestamp();
        let wait = response
            .headers()
            .get("retry-after")
            .and_then(|h| h.to_str().ok())
            .and_then(|v| {
                v.parse::<i64>().ok().or_else(|| {
                    httpdate::parse_http_date(v)
                        .ok()?
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                        .map(|t| t.as_secs() as i64 - now)
                })
            })
            .unwrap_or_default();
        let until = now.saturating_add(wait.max(1800)).saturating_add(1);
        fs::write(RETRY, until.max(cooldown()).to_string())?;
        anyhow::bail!("Garmin rate limit, waiting before retry")
    }
    Ok(response)
}
struct Garmin<'a> {
    app: &'a App,
    auth: V,
}
fn list(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
impl Garmin<'_> {
    async fn refresh(&mut self) -> Result<()> {
        let id = self.auth["di_client_id"]
            .as_str()
            .context("missing client")?;
        let v = check_limit(
            self.app
                .http
                .post("https://diauth.garmin.com/di-oauth2-service/oauth/token")
                .basic_auth(id, Some(""))
                .form(&[
                    ("client_id", id),
                    ("grant_type", "refresh_token"),
                    (
                        "refresh_token",
                        self.auth["di_refresh_token"]
                            .as_str()
                            .context("missing refresh")?,
                    ),
                ])
                .send()
                .await?,
        )?
        .error_for_status()?
        .json::<V>()
        .await?;
        ensure!(v["access_token"].is_string(), "refresh rejected");
        self.auth["di_token"] = v["access_token"].clone();
        if v["refresh_token"].is_string() {
            self.auth["di_refresh_token"] = v["refresh_token"].clone()
        }
        let mut temp = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(format!("{FILE}.tmp"))?;
        temp.write_all(&serde_json::to_vec(&self.auth)?)?;
        temp.sync_all()?;
        fs::rename(format!("{FILE}.tmp"), FILE)?;
        Ok(())
    }
    async fn get(&mut self, path: &str) -> Result<V> {
        if self.personal() {
            return self.personal_get(path).await;
        }
        let url = format!("https://connectapi.garmin.com/{path}");
        for attempt in 0..2 {
            ensure!(Utc::now().timestamp() >= cooldown(), "Garmin cooldown");
            let r = check_limit(
                self.app
                    .http
                    .get(&url)
                    .bearer_auth(self.auth["di_token"].as_str().context("missing token")?)
                    .header("Accept", "application/json")
                    .send()
                    .await?,
            )?;
            let status = r.status().as_u16();
            if status == 401 && attempt == 0 && self.auth["readOnly"] != true {
                self.refresh().await?;
                continue;
            }
            if matches!(status, 204 | 404) {
                return Ok(V::Null);
            }
            ensure!(
                status == 200,
                "Garmin {} returned {status}",
                path.split('/').next().unwrap()
            );
            let body = r.bytes().await?;
            return if body.is_empty() {
                Ok(V::Null)
            } else {
                Ok(serde_json::from_slice(&body)?)
            };
        }
        anyhow::bail!("Garmin authentication failed")
    }
    async fn day(&mut self, d: &str, user: &str, b: &mut Batch, historical: bool) -> Result<()> {
        let midnight = ms(&json!(format!("{d}T00:00:00Z")));
        let daily = self
            .get(&format!(
                "usersummary-service/usersummary/daily/{user}?calendarDate={d}"
            ))
            .await?;
        ensure!(daily["privacyProtected"] != true, "private profile");
        if ms(&daily["wellnessStartTimeGmt"]) <= 0 && !self.personal() {
            ensure!(historical, "daily summary pending");
            let weights = self
                .get(&format!(
                    "weight-service/weight/range/{d}/{d}?includeAll=true"
                ))
                .await?;
            weights_into(&weights, b);
            return self.activities(d, b).await;
        }
        let mut daily = daily;
        let mut extra = json!({});
        copy(
            &mut extra,
            &daily,
            "totalKilocalories dailyStepGoal intensityMinutesGoal userFloorsAscendedGoal lastSevenDaysAvgRestingHeartRate averageStressLevel maxStressLevel bodyBatteryMostRecentValue averageMonitoringRespirationValue",
        );
        if daily.is_object() {
            daily["extra"] = extra;
        }
        put(b, "dailystats", ms(&daily["wellnessStartTimeGmt"]), daily);
        let wellness = "wellness-service/wellness";
        let hr = self
            .get(&format!("{wellness}/dailyHeartRate/{user}?date={d}"))
            .await?;
        let stress = self.get(&format!("{wellness}/dailyStress/{d}")).await?;
        let breath = self
            .get(&format!("{wellness}/daily/respiration/{d}"))
            .await?;
        battery_into(&stress, b);
        for (series, name, key) in [
            (&hr["heartRateValues"], "heartrateintraday", "heartrate"),
            (
                &stress["stressValuesArray"],
                "stressintraday",
                "stresslevel",
            ),
            (
                &breath["respirationValuesArray"],
                "breathingrateintraday",
                "breathingrate",
            ),
        ] {
            for v in list(series) {
                if v[1].is_number() {
                    put(b, name, ms(&v[0]), json!({(key):v[1]}))
                }
            }
        }
        let steps = self
            .get(&format!("{wellness}/dailySummaryChart/{user}?date={d}"))
            .await?;
        for v in list(&steps) {
            if v["steps"].is_number() {
                put(
                    b,
                    "stepsintraday",
                    ms(&v["startGMT"]),
                    json!({"stepscount":v["steps"]}),
                )
            }
        }
        let hrv = self.get(&format!("hrv-service/hrv/{d}")).await?;
        for v in list(&hrv["hrvReadings"]) {
            put(b, "hrv_intraday", ms(&v["readingTimeGMT"]), v.clone())
        }
        let mut sleep = self
            .get(&format!(
                "{wellness}/dailySleepData/{user}?date={d}&nonSleepBufferMinutes=60"
            ))
            .await?;
        if self.personal() && sleep.is_object() {
            sleep["avgOvernightHrv"] = hrv["hrvSummary"]["lastNightAvg"].clone();
            sleep["restingHeartRate"] = hr["restingHeartRate"].clone();
        }
        sleep_points(&sleep, b);
        for (path, name) in [
            (format!("fitnessage-service/fitnessage/{d}"), "fitnessage"),
            (
                format!(
                    "metrics-service/metrics/racepredictions/daily/{user}?fromCalendarDate={d}&toCalendarDate={d}"
                ),
                "racepredictions",
            ),
            (
                format!("metrics-service/metrics/maxmet/daily/{d}/{d}"),
                "vo2_max",
            ),
            (
                format!("weight-service/weight/range/{d}/{d}?includeAll=true"),
                "bodycomposition",
            ),
            (
                format!("lifestylelogging-service/dailyLog/{d}"),
                "supplement",
            ),
        ] {
            let data = self.get(&path).await?;
            match name {
                "bodycomposition" => weights_into(&data, b),
                "supplement" => {
                    if !list(&data["dailyLogsReport"]).is_empty() {
                        put(
                            b,
                            name,
                            midnight,
                            json!({"measurement":"lifestyle","extra":data["dailyLogsReport"]}),
                        )
                    }
                }
                "vo2_max" => {
                    if data[0]["generic"]["vo2MaxPreciseValue"].is_number() {
                        put(
                            b,
                            name,
                            midnight,
                            json!({"vo2_max_value":data[0]["generic"]["vo2MaxPreciseValue"]}),
                        )
                    }
                }
                "racepredictions" => {
                    if data[0]["time5K"].is_number() {
                        put(b, name, midnight, data[0].clone())
                    }
                }
                _ => {
                    if data["fitnessAge"].is_number() {
                        put(b, name, midnight, data)
                    }
                }
            }
        }
        if !self.personal() {
            self.training(d, b).await?;
        }
        self.activities(d, b).await
    }
    async fn training(&mut self, d: &str, b: &mut Batch) -> Result<()> {
        let mut x = json!({});
        let ready = self
            .get(&format!("metrics-service/metrics/trainingreadiness/{d}"))
            .await?;
        if let Some(v) = list(&ready)
            .iter()
            .filter(|v| v["score"].is_number())
            .max_by_key(|v| (v["primaryActivityTracker"] == true, ms(&v["timestamp"])))
        {
            copy(
                &mut x,
                v,
                "score recoveryTime acuteLoad hrvWeeklyAverage sleepScoreFactorPercent recoveryTimeFactorPercent acwrFactorPercent stressHistoryFactorPercent hrvFactorPercent sleepHistoryFactorPercent",
            );
        }
        let status = self
            .get(&format!(
                "metrics-service/metrics/trainingstatus/aggregated/{d}"
            ))
            .await?;
        if let Some(v) = status["mostRecentTrainingStatus"]["latestTrainingStatusData"]
            .as_object()
            .and_then(|m| {
                m.values()
                    .max_by_key(|v| (v["primaryTrainingDevice"] == true, ms(&v["timestamp"])))
            })
        {
            copy(&mut x, v, "trainingStatus weeklyTrainingLoad fitnessTrend");
            copy(
                &mut x,
                &v["acuteTrainingLoadDTO"],
                "dailyTrainingLoadAcute dailyTrainingLoadChronic dailyAcuteChronicWorkloadRatio",
            );
        }
        for kind in ["endurancescore", "hillscore"] {
            let v = self
                .get(&format!("metrics-service/metrics/{kind}?calendarDate={d}"))
                .await?;
            if v["overallScore"].is_number() {
                x[kind] = v["overallScore"].clone()
            }
            if kind == "hillscore" {
                copy(&mut x, &v, "strengthScore enduranceScore")
            }
        }
        if x.as_object().is_some_and(|fields| !fields.is_empty()) {
            put(
                b,
                "supplement",
                ms(&json!(format!("{d}T00:00:00Z"))),
                json!({"measurement":"training","extra":x}),
            );
        }
        Ok(())
    }
    async fn laps(&mut self, id: i64, tags: &V, b: &mut Batch) -> Result<()> {
        let laps = self
            .get(&format!("activity-service/activity/{id}/splits"))
            .await?;
        for (i, l) in list(&laps["lapDTOs"]).iter().enumerate() {
            let mut p = tags.clone();
            p["index"] = json!(i + 1);
            let mut metrics = json!({});
            copy(
                &mut metrics,
                l,
                "averageRunCadence maxHR maxSpeed maxPower normalizedPower groundContactTime strideLength verticalOscillation verticalRatio elevationGain elevationLoss",
            );
            swim::lap(&mut metrics, l);
            p["extra"] = metrics;
            for (k, f) in [
                ("avg_hr", "averageHR"),
                ("distance", "distance"),
                ("avg_speed", "averageSpeed"),
                ("avg_power", "averagePower"),
                ("calories", "calories"),
                ("elapsed_time", "elapsedDuration"),
                ("cycles", "steps"),
                ("avg_temperature", "averageTemperature"),
            ] {
                p[k] = l[f].clone()
            }
            if p["elapsed_time"].is_null() {
                p["elapsed_time"] = l["duration"].clone();
            }
            put(b, "activitylap", ms(&l["startTimeGMT"]), p)
        }
        Ok(())
    }
    async fn activities(&mut self, d: &str, b: &mut Batch) -> Result<()> {
        let mut offset = 0;
        loop {
            let data=self.get(&format!("activitylist-service/activities/search/activities?startDate={d}&endDate={d}&start={offset}&limit=50")).await?;
            for a in list(&data) {
                let Some(id) = a["activityId"].as_i64() else {
                    continue;
                };
                let start = ms(&a["startTimeGMT"]);
                ensure!(start > 0, "invalid activity time");
                let sport = &a["activityType"]["typeKey"];
                let selector = format!(
                    "{}-{}",
                    chrono::DateTime::from_timestamp_millis(start)
                        .unwrap()
                        .format("%Y%m%dT%H%M%SUTC"),
                    sport.as_str().unwrap_or("other")
                );
                let tags = json!({"activityid":id.to_string(),"activity_id":id,"activityselector":selector,"activityname":sport});
                let mut summary = a.clone();
                let mut metrics = json!({});
                copy(
                    &mut metrics,
                    a,
                    "averageRunCadence maxRunCadence averagePower maxPower normalizedPower averageRunningCadenceInStepsPerMinute averageGroundContactTime averageVerticalOscillation averageVerticalRatio averageStrideLength trainingLoad peakTrainingEffect aerobicTrainingEffect anaerobicTrainingEffect",
                );
                swim::metrics(&mut metrics, a);
                if metrics != json!({}) {
                    summary["extra"] = metrics;
                }
                summary["activityid"] = json!(id.to_string());
                summary["activity_id"] = json!(id);
                summary["activityselector"] = json!(selector);
                summary["activitytype"] = sport.clone();
                summary["device_id"] = a["deviceId"].clone();
                put(b, "activitysummary", start, summary);
                if self.personal() {
                    self.fit(id, &tags, start, b).await?;
                    continue;
                }
                let details=self.get(&format!("activity-service/activity/{id}/details?maxChartSize=100000&maxPolylineSize=100000")).await?;
                track(&details, &tags, start, b);
                self.laps(id, &tags, b).await?;
            }
            if list(&data).len() < 50 {
                break;
            }
            offset += 50;
        }
        Ok(())
    }
}
fn weights_into(data: &V, b: &mut Batch) {
    let name = "bodycomposition";
    for day in list(&data["dailyWeightSummaries"]) {
        for w in list(&day["allWeightMetrics"]) {
            put(
                b,
                name,
                ms(&w["timestampGMT"]),
                json!({"weight":w["weight"],"sourcetype":w["sourceType"],"frequency":w["frequency"],"extra":w}),
            )
        }
    }
}
fn copy(out: &mut V, v: &V, keys: &str) {
    for k in keys.split_whitespace() {
        if v[k].is_number() {
            out[k] = v[k].clone()
        }
    }
}
fn track(data: &V, tags: &V, start: i64, b: &mut Batch) {
    let desc = list(&data["metricDescriptors"]);
    for rec in list(&data["activityDetailMetrics"]) {
        let mut p = tags.clone();
        let mut t = 0;
        let mut extra = json!({});
        for f in desc {
            let Some(i) = f["metricsIndex"].as_u64() else {
                continue;
            };
            let v = &rec["metrics"][i as usize];
            let key = match f["key"].as_str().unwrap_or("") {
                "directTimestamp" => {
                    t = ms(v);
                    continue;
                }
                "directHeartRate" => "heartrate",
                "directLatitude" => "latitude",
                "directLongitude" => "longitude",
                "directElevation" => "altitude",
                "sumDistance" => "distance",
                "directSpeed" => "speed",
                "directPower" => "power",
                "directRunCadence" | "directBikeCadence" => "cadence",
                "directAirTemperature" => "temperature",
                "directFractionalCadence" => "fractional_cadence",
                "sumAccumulatedPower" => "accumulated_power",
                k => {
                    if v.is_number() && k.starts_with("direct") {
                        extra[&k[6..]] = v.clone()
                    }
                    continue;
                }
            };
            p[key] = v.clone()
        }
        if t > 0 {
            p["extra"] = extra;
            p["durationseconds"] = json!((t - start) as f64 / 1000.);
            put(b, "activitygps", t, p)
        }
    }
}
fn sleep_points(s: &V, b: &mut Batch) {
    let mut dto = s["dailySleepDTO"].clone();
    let end = ms(&dto["sleepEndTimestampGMT"]);
    if end == 0 {
        return;
    }
    dto["sleepScore"] = dto["sleepScores"]["overall"]["value"].clone();
    for k in [
        "restlessMomentsCount",
        "avgOvernightHrv",
        "bodyBatteryChange",
        "restingHeartRate",
        "avgSkinTempDeviationC",
        "avgSkinTempDeviationF",
    ] {
        dto[k] = s[k].clone()
    }
    put(b, "sleepsummary", end, dto);
    for (arr, key, field, time) in [
        (
            "sleepMovement",
            "sleepmovementactivitylevel",
            "activityLevel",
            "startGMT",
        ),
        (
            "sleepLevels",
            "sleepstagelevel",
            "activityLevel",
            "startGMT",
        ),
        (
            "sleepRestlessMoments",
            "sleeprestlessvalue",
            "value",
            "startGMT",
        ),
        (
            "wellnessEpochSPO2DataDTOList",
            "spo2reading",
            "spo2Reading",
            "epochTimestamp",
        ),
        (
            "wellnessEpochRespirationDataDTOList",
            "respirationvalue",
            "respirationValue",
            "startTimeGMT",
        ),
        ("sleepHeartRate", "heartrate", "value", "startGMT"),
        ("sleepStress", "stressvalue", "value", "startGMT"),
        ("sleepBodyBattery", "bodybattery", "value", "startGMT"),
        ("hrvData", "hrvdata", "value", "startGMT"),
    ] {
        for p in list(&s[arr]) {
            if !p[field].is_number() {
                continue;
            }
            let t = ms(&p[time]);
            let mut point = json!({(key):p[field]});
            if ms(&p["endGMT"]) > t {
                point[format!("{key}seconds").replace("levelseconds", "seconds")] =
                    json!((ms(&p["endGMT"]) - t) / 1000)
            }
            put(b, "sleepintraday", t, point)
        }
    }
}
// Restore separate lap start times lost by older InfluxDB imports.
pub async fn restore_laps(app: &App, day: &str) -> Result<()> {
    use chrono::TimeZone;
    let d = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")?;
    let midnight = |date: chrono::NaiveDate| {
        Amsterdam
            .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
            .single()
            .and_then(|t| t.timestamp_nanos_opt())
            .context("date outside range")
    };
    let rows = app
        .read(
            "activitysummary",
            midnight(d)?,
            midnight(d.succ_opt().context("missing next date")?)?,
        )
        .await?;
    let cols = app.cols("activitysummary");
    let mut client = Garmin {
        app,
        auth: personal::active()?,
    };
    for (_, row) in latest(rows, cols) {
        let field = |k| &row[ix(cols, k).unwrap()];
        if field("elapsedduration").as_f64().unwrap_or_default() <= 0.0 {
            continue;
        }
        let id = field("activity_id")
            .as_i64()
            .context("missing activity id")?;
        let tags = json!({"activityid":id.to_string(),"activity_id":id,"activityselector":field("activityselector"),"activityname":field("activitytype")});
        let mut b = Batch::new();
        client.laps(id, &tags, &mut b).await?;
        let count = b.get("activitylap").map_or(0, |p| p.len());
        let changed = app
            .save(b, field("device").as_str().unwrap_or("Garmin"))
            .await?;
        eprintln!("{count} Garmin laps, {changed} changes");
    }
    Ok(())
}
fn battery_into(stress: &V, batch: &mut Batch) {
    for point in list(&stress["bodyBatteryValuesArray"]) {
        // Connect includes a status before the level. Personal API uses [time, level].
        let level = if list(point).len() >= 3 {
            &point[2]
        } else {
            &point[1]
        };
        if level.as_f64().is_some_and(|v| (0.0..=100.0).contains(&v)) {
            put(
                batch,
                "bodybatteryintraday",
                ms(&point[0]),
                json!({"bodybatterylevel":level}),
            );
        }
    }
}

// Repair the last uploaded day on startup even when no new upload triggers a sync.
async fn repair_battery(app: &App) -> Result<()> {
    let last: i64 = fs::read_to_string("/data/session/checkpoint")?
        .trim()
        .parse()?;
    let day = chrono::DateTime::from_timestamp_millis(last)
        .context("invalid upload")?
        .with_timezone(&Amsterdam)
        .date_naive();
    let start = day
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(Amsterdam)
        .single()
        .context("invalid day")?
        .timestamp_nanos_opt()
        .context("invalid date")?;
    let end = last * 1_000_000 + 1;
    let latest = |rows: Vec<Row>| rows.iter().filter_map(|r| r[0].as_i64()).max().unwrap_or(0);
    let stress = latest(app.read("stressintraday", start, end).await?);
    let battery = latest(app.read("bodybatteryintraday", start, end).await?);
    if stress > battery + 900_000_000_000 {
        let mut client = Garmin {
            app,
            auth: personal::active()?,
        };
        if !client.personal() {
            let data = client
                .get(&format!("wellness-service/wellness/dailyStress/{day}"))
                .await?;
            let mut batch = Batch::new();
            battery_into(&data, &mut batch);
            app.save(batch, "Garmin").await?;
        }
    }
    Ok(())
}
async fn sync(app: &App) -> Result<i64> {
    let mut client = Garmin {
        app,
        auth: personal::active()?,
    };
    if client.personal() {
        return personal::sync(&mut client).await;
    }
    if std::path::Path::new("/data/session/request-refresh").exists() {
        client.refresh().await?;
        fs::remove_file("/data/session/request-refresh")?;
        eprintln!("Garmin OAuth session refreshed");
    }
    let dev = client
        .get("device-service/deviceservice/mylastused")
        .await?;
    let t = ms(&dev["lastUsedDeviceUploadTime"]);
    ensure!(t > 0, "no upload timestamp");
    let last = fs::read_to_string("/data/session/checkpoint")
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    if t <= last {
        return Ok(t);
    }
    let profile = client.get("userprofile-service/socialProfile").await?;
    let user = profile["displayName"].as_str().context("no profile")?;
    let date = |t| {
        chrono::DateTime::from_timestamp_millis(t)
            .unwrap()
            .with_timezone(&Amsterdam)
            .date_naive()
    };
    let mut day = if last == 0 {
        date(t)
    } else {
        date(last.min(t))
    };
    let device = dev["lastUsedDeviceName"].as_str().unwrap_or("Garmin");
    loop {
        let mut b = Batch::new();
        let result = client
            .day(&day.to_string(), user, &mut b, last == 0 || day < date(t))
            .await;
        if last == 0 && result.is_ok() && b.is_empty() {
            anyhow::bail!("daily summary pending");
        }
        if let Err(error) = result {
            // Retain successful measurements but leave the watermark unchanged for retry.
            app.save(b, device).await?;
            return Err(error);
        }
        let done = day == date(t);
        if done {
            put(
                &mut b,
                "devicesync",
                t,
                json!({"device_name":device,"imageurl":dev["imageUrl"]}),
            )
        }
        let activities = b.get("activitysummary").map_or(0, |rows| rows.len());
        eprintln!(
            "{} series, {} changed rows",
            b.len(),
            app.save(b, device).await?
        );
        if done {
            if last == 0 {
                history::initial(app, day, device, activities).await?;
            }
            break;
        }
        day = day.succ_opt().unwrap();
        if !app.settings.borrow().polling {
            return Ok(last);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    fs::write("/data/session/checkpoint.tmp", t.to_string())?;
    fs::rename("/data/session/checkpoint.tmp", "/data/session/checkpoint")?;
    Ok(t)
}
pub async fn run(app: App) {
    let mut changes = app.settings.subscribe();
    let mut check_battery = true;
    if let Ok(bytes) = fs::read(LAST)
        && let Ok(status) = serde_json::from_slice::<V>(&bytes)
        && status["checked"].is_i64()
    {
        *app.status.write().await = status;
    }
    loop {
        let config = *changes.borrow_and_update();
        if !std::path::Path::new(FILE).is_file() && !personal::saved() {
            *app.status.write().await = json!({"ok":false,"login":true});
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }
        if !config.polling {
            let _ = changes.changed().await;
            continue;
        }
        if check_battery && cooldown() <= Utc::now().timestamp() {
            check_battery = false;
            if std::path::Path::new("/data/session/checkpoint").exists()
                && repair_battery(&app).await.is_err()
            {
                eprintln!("Body Battery repair unavailable, continuing normal sync");
            }
        }
        let checked = app.status.read().await["checked"]
            .as_i64()
            .unwrap_or_default();
        let due = (checked + config.interval as i64 * 60000).max(cooldown().saturating_mul(1000));
        let delay = due - Utc::now().timestamp_millis();
        if delay > 0 {
            let busy = if cooldown() <= Utc::now().timestamp() {
                let a = app.clone();
                match tokio::spawn(async move { history::tick(&a).await })
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("history worker interrupted")))
                {
                    Ok(active) => active,
                    Err(_) => {
                        eprintln!("History state unavailable");
                        false
                    }
                }
            } else {
                false
            };
            let wait =
                (due - Utc::now().timestamp_millis()).clamp(0, if busy { 2000 } else { 86400000 });
            tokio::select! {
              _=tokio::time::sleep(std::time::Duration::from_millis(wait as u64))=>{},
              _=changes.changed()=>{},
              _=app.wake.notified()=>{},
            }
            continue;
        }
        let a = app.clone();
        let r = tokio::spawn(async move { sync(&a).await })
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("sync worker interrupted")));
        if let Err(e) = &r {
            eprintln!(
                "sync failed: {}",
                e.to_string()
                    .split(" for url")
                    .next()
                    .unwrap_or("request failure")
            )
        }
        let mut status = app.status.write().await;
        let watch = if let Ok(t) = r {
            if t == 0 { V::Null } else { json!(t) }
        } else {
            status["watch"].clone()
        };
        *status = json!({"ok":r.is_ok(),"watch":watch,"checked":Utc::now().timestamp_millis(),"retryAfter":cooldown().saturating_mul(1000)});
        if fs::write(format!("{LAST}.tmp"), status.to_string())
            .and_then(|_| fs::rename(format!("{LAST}.tmp"), LAST))
            .is_err()
        {
            eprintln!("Could not persist poll time");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn battery_reads_connect_and_personal_levels() {
        let mut b = Batch::new();
        battery_into(
            &json!({"bodyBatteryValuesArray":[[1,"MEASURED",63,3.0],[2,100],[3,"OFF_WRIST",null],[4,-1],[5,101]]}),
            &mut b,
        );
        let rows = &b["bodybatteryintraday"];
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[&(1_000_000, String::new())]["bodybatterylevel"], 63);
        assert_eq!(rows[&(2_000_000, String::new())]["bodybatterylevel"], 100);
    }
    #[test]
    fn track_preserves_float_milliseconds() {
        let d = json!({"metricDescriptors":[{"key":"directTimestamp","metricsIndex":0},{"key":"directGroundContactTime","metricsIndex":1},{"key":"directPower","metricsIndex":2}],"activityDetailMetrics":[{"metrics":[1700000000123.0,250,310]}]});
        let mut b = Batch::new();
        track(&d, &json!({"activityid":"123"}), 1700000000000, &mut b);
        let x = &b["activitygps"][&(1700000000123000000, "123".to_string())];
        assert_eq!(x["extra"]["GroundContactTime"], 250);
        assert_eq!(x["power"], 310);
    }
    #[test]
    fn latest_revision_wins() {
        let v = json!([["time"], ["activityid"], ["revision"]]);
        let rows = latest(
            vec![
                vec![json!(1), json!("a"), json!(2)],
                vec![json!(1), json!("a"), V::Null],
                vec![json!(1), json!("b"), V::Null],
            ],
            v.as_array().unwrap(),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[&(1, "a".to_string())][2], 2);
    }
    #[test]
    fn sleep_merges_samples() {
        let s = json!({"dailySleepDTO":{"sleepEndTimestampGMT":3000},"sleepHeartRate":[{"startGMT":1000,"value":65}],"sleepLevels":[{"startGMT":"1970-01-01T00:00:01.000","endGMT":3000,"activityLevel":0}]});
        let mut b = Batch::new();
        sleep_points(&s, &mut b);
        let r = &b["sleepintraday"][&(1000000000, String::new())];
        assert_eq!(r["sleepstageseconds"], 2);
        assert_eq!(r["heartrate"], 65);
    }
}

// Zone limits belong to the recorded activity. Never change the collector's
// refresh token from a dashboard request.
pub async fn zone_limits(app: &App, id: u64) -> Result<[u64; 5]> {
    let path = format!("/data/session/zones-{id}.json");
    if let Ok(bytes) = fs::read(&path)
        && let Ok(cached) = serde_json::from_slice(&bytes)
    {
        return Ok(cached);
    }
    ensure!(!personal::saved(), "No historical zone boundaries");
    let auth: V = serde_json::from_slice(&fs::read(FILE)?)?;
    ensure!(Utc::now().timestamp() >= cooldown(), "Garmin cooldown");
    let data: V = check_limit(
        app.http
            .get(format!(
                "https://connectapi.garmin.com/activity-service/activity/{id}/hrTimeInZones"
            ))
            .bearer_auth(auth["di_token"].as_str().context("missing token")?)
            .header("Accept", "application/json")
            .timeout(std::time::Duration::from_secs(3))
            .send()
            .await?,
    )?
    .error_for_status()?
    .json()
    .await?;
    let mut limits = [0; 5];
    for row in list(&data) {
        let n = row["zoneNumber"].as_u64().unwrap_or_default();
        if (1..=5).contains(&n) {
            limits[n as usize - 1] = row["zoneLowBoundary"].as_u64().unwrap_or_default();
        }
    }
    ensure!(
        limits[0] > 0 && limits[4] < 300 && limits.windows(2).all(|p| p[0] < p[1]),
        "missing limits"
    );
    if let Ok(mut file) = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
    {
        let _ = file.write_all(&serde_json::to_vec(&limits)?);
    }
    Ok(limits)
}
