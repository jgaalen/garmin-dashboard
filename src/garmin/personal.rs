use super::*;
use std::collections::BTreeSet;
use std::io::{Cursor, Read};

pub(crate) const KEYFILE: &str = "/data/session/personal.json";
const BASE: &str = "https://personal.connectapi.garmin.com";
pub(crate) fn saved() -> bool {
    std::path::Path::new(KEYFILE).is_file()
}
pub(crate) fn active() -> Result<V> {
    let path = if saved() { KEYFILE } else { FILE };
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
async fn exchange(app: &App, key: &str) -> Result<V, StatusCode> {
    let res = app
        .http
        .post(format!(
            "{BASE}/personalapitoken-service/personal-api/personal-api-key/token"
        ))
        .header("Authorization", format!("ApiKey {key}"))
        .header("Accept", "*/*")
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    match res.status().as_u16() {
        200 => {}
        400 | 401 | 403 | 404 => return Err(StatusCode::UNAUTHORIZED),
        429 => return Err(StatusCode::TOO_MANY_REQUESTS),
        _ => return Err(StatusCode::BAD_GATEWAY),
    }
    let body = res.text().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    let token = body.trim().trim_matches('"');
    if token.is_empty() || token.contains(char::is_whitespace) {
        return Err(StatusCode::BAD_GATEWAY);
    }
    Ok(json!({"key":key,"token":token,"renew":Utc::now().timestamp()+23*3600}))
}
impl Garmin<'_> {
    pub(super) fn personal(&self) -> bool {
        self.auth["key"].is_string()
    }
    async fn renew_key(&mut self) -> Result<()> {
        let key = self.auth["key"].as_str().context("missing key")?;
        let fresh = exchange(self.app, key)
            .await
            .map_err(|_| anyhow::anyhow!("Personal API renewal failed"))?;
        self.auth["token"] = fresh["token"].clone();
        self.auth["renew"] = fresh["renew"].clone();
        if self.auth["temporary"] != true {
            let _g = self.app.setup.lock().await;
            if saved() && active()?["key"] == self.auth["key"] {
                login::persist(KEYFILE.as_ref(), &self.auth, true)?;
            }
        }
        Ok(())
    }
    async fn personal_request(&mut self, path: &str) -> Result<Option<reqwest::Response>> {
        ensure!(Utc::now().timestamp() >= cooldown(), "Garmin cooldown");
        if self.auth["renew"].as_i64().unwrap_or_default() <= Utc::now().timestamp() {
            self.renew_key().await?;
        }
        for attempt in 0..2 {
            tokio::time::sleep(std::time::Duration::from_millis(650)).await;
            let r = self
                .app
                .http
                .get(format!("{BASE}/{path}"))
                .header("Accept", "*/*")
                .bearer_auth(self.auth["token"].as_str().context("token missing")?)
                .send()
                .await?;
            let status = r.status().as_u16();
            if status == 401 && attempt == 0 {
                self.renew_key().await?;
                continue;
            }
            if status == 429 && self.auth["temporary"] != true {
                check_limit(r)?;
                anyhow::bail!("rate limit")
            }
            if matches!(status, 204 | 404) {
                return Ok(None);
            }
            ensure!(
                status == 200,
                "Personal API {} returned {status}",
                path.split('/').next().unwrap()
            );
            return Ok(Some(r));
        }
        anyhow::bail!("token rejected")
    }
    pub(super) async fn raw(&mut self, path: &str) -> Result<V> {
        match self.personal_request(path).await? {
            None => Ok(V::Null),
            Some(r) => {
                let buf = r.bytes().await?;
                if buf.is_empty() {
                    Ok(V::Null)
                } else {
                    Ok(serde_json::from_slice(&buf)?)
                }
            }
        }
    }
    // Translate only supported calls. Never send a personal token to the mobile API.
    pub(super) async fn personal_get(&mut self, path: &str) -> Result<V> {
        let d = path.split('?').next().unwrap().rsplit('/').next().unwrap();
        let arg = path
            .split_once('=')
            .map(|(_, x)| x.split('&').next().unwrap())
            .unwrap_or("");
        if path.starts_with("usersummary-service/usersummary/daily/") {
            return self
                .raw(&format!(
                    "usersummary-service/usersummary/daily?calendarDate={arg}"
                ))
                .await;
        }
        if path.starts_with("wellness-service/wellness/dailyHeartRate/") {
            return self
                .raw(&format!(
                    "wellness-service/wellness/dailyHeartRate?date={arg}"
                ))
                .await;
        }
        if path.starts_with("wellness-service/wellness/dailyStress/") {
            let rows = self
                .raw(&format!(
                    "wellness-service/wellness/bodyBattery/reports/daily?startDate={d}&endDate={d}"
                ))
                .await?;
            let mut points = vec![];
            for row in list(&rows) {
                for p in list(&row["bodyBatteryValuesArray"]) {
                    if let Some(level) = list(p)
                        .get(2)
                        .or_else(|| list(p).get(1))
                        .filter(|n| n.is_number())
                    {
                        points.push(json!([p[0], level]));
                    }
                }
            }
            return Ok(json!({"bodyBatteryValuesArray":points}));
        }
        if path.starts_with("wellness-service/wellness/dailySleepData/") {
            let dto = self
                .raw(&format!("sleep-service/sleep/dailySleep?date={arg}"))
                .await?;
            return Ok(if dto["dailySleepDTO"].is_object() {
                dto
            } else {
                json!({"dailySleepDTO":dto})
            });
        }
        if path.starts_with("fitnessage-service/fitnessage/") {
            let age = self
                .raw(&format!("fitnessage-service/fitnessage/v2/{d}"))
                .await?;
            return Ok(if age.is_array() { age[0].clone() } else { age });
        }
        if path.starts_with("activitylist-service/")
            || path.starts_with("hrv-service/")
            || path.starts_with("weight-service/")
            || path.starts_with("metrics-service/metrics/maxmet/")
        {
            return self.raw(path).await;
        }
        Ok(V::Null)
    }
    pub(super) async fn fit(&mut self, id: i64, tags: &V, start: i64, b: &mut Batch) -> Result<()> {
        let Some(mut response) = self
            .personal_request(&format!("download-service/files/activity/{id}"))
            .await?
        else {
            self.auth["fitWarning"] = json!(true);
            return Ok(());
        };
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= 32 * 1024 * 1024,
                "oversized activity"
            );
            bytes.extend_from_slice(&chunk)
        }
        let tags = tags.clone();
        let data = tokio::task::spawn_blocking(move || decode_fit(bytes, tags, start)).await?;
        match data {
            Ok(points) => {
                for (k, v) in points {
                    b.entry(k).or_default().extend(v)
                }
            }
            Err(_) => {
                eprintln!("Activity file could not be decoded, keeping summary");
                self.auth["fitWarning"] = json!(true);
            }
        }
        Ok(())
    }
}
fn decode_fit(bytes: Vec<u8>, tags: V, start: i64) -> Result<Batch> {
    let mut data = bytes;
    if data.starts_with(b"PK") {
        let mut ar = zip::ZipArchive::new(Cursor::new(data))?;
        let index = ar
            .file_names()
            .position(|f| f.to_ascii_lowercase().ends_with(".fit"))
            .context("no FIT file")?;
        let file = ar.by_index(index)?;
        data = Vec::new();
        file.take(64 * 1024 * 1024 + 1).read_to_end(&mut data)?;
        ensure!(data.len() <= 64 * 1024 * 1024, "large FIT file");
    }
    Ok(fit_points(&fitparser::from_bytes(&data)?, tags, start))
}
pub(crate) fn fit_points(records: &[fitparser::FitDataRecord], tags: V, start: i64) -> Batch {
    let mut batch = Batch::new();
    let mut lap = 0;
    let pool = swim::Pool::read(records);
    for rec in records {
        use fitparser::profile::MesgNum;
        let is_lap = match rec.kind() {
            MesgNum::Lap => true,
            MesgNum::Record => false,
            _ => continue,
        };
        let mut p = tags.clone();
        let mut t = 0;
        for field in rec.fields() {
            let name = field.name();
            if name == if is_lap { "start_time" } else { "timestamp" } {
                if let fitparser::Value::Timestamp(stamp) = field.value() {
                    t = stamp.timestamp_millis();
                }
                continue;
            }
            let key = if is_lap {
                match name {
                    "avg_heart_rate" => "avg_hr",
                    "total_distance" => "distance",
                    "avg_speed" | "enhanced_avg_speed" => "avg_speed",
                    "avg_power" => "avg_power",
                    "total_calories" => "calories",
                    "total_elapsed_time" => "elapsed_time",
                    "total_cycles" => "cycles",
                    "avg_temperature" => "avg_temperature",
                    _ => continue,
                }
            } else {
                match name {
                    "position_lat" => "latitude",
                    "position_long" => "longitude",
                    "heart_rate" => "heartrate",
                    "enhanced_altitude" | "altitude" => "altitude",
                    "enhanced_speed" | "speed" => "speed",
                    "power" | "cadence" | "distance" | "temperature" | "fractional_cadence"
                    | "accumulated_power" => name,
                    _ => continue,
                }
            };
            let v = json!(field.value());
            if let Some(n) = v.as_f64() {
                p[key] = if name.starts_with("position_") {
                    json!(n * 180. / 2147483648.)
                } else {
                    v
                };
            }
        }
        if is_lap {
            lap += 1;
            p["index"] = json!(lap);
            pool.attach(rec, t, &mut p);
            put(&mut batch, "activitylap", t, p)
        } else {
            p["durationseconds"] = json!((t - start) as f64 / 1000.);
            put(&mut batch, "activitygps", t, p)
        }
    }
    batch
}

pub(super) async fn sync(c: &mut Garmin<'_>) -> Result<i64> {
    let now = Utc::now();
    let today = now.with_timezone(&Amsterdam).date_naive();
    let path = "/data/session/checkpoint";
    let last = fs::read_to_string(path)
        .ok()
        .and_then(|s| s.parse::<i64>().ok());
    let first = last.is_none();
    // No device watermark in the Personal API. Poll today, and revisit
    // yesterday on rollover to pick up overnight uploads.
    let mut day = last
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| t.with_timezone(&Amsterdam).date_naive().min(today))
        .unwrap_or(today);
    loop {
        let mut b = Batch::new();
        c.day(&day.to_string(), "personal", &mut b, true).await?;
        let count = b.get("activitysummary").map_or(0, |v| v.len());
        c.app.save(b, "Garmin").await?;
        if first {
            history::initial(c.app, today, "Garmin", count).await?;
        }
        if day == today {
            break;
        }
        day = day.succ_opt().context("invalid date")?;
        if !c.app.settings.borrow().polling {
            return Ok(last.unwrap_or_default());
        }
    }
    fs::write(format!("{path}.tmp"), now.timestamp_millis().to_string())?;
    fs::rename(format!("{path}.tmp"), path)?;
    Ok(0)
}

fn fields(app: &App, name: &str, batch: &Batch) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for row in batch.get(name).into_iter().flat_map(|m| m.values()) {
        for col in app.cols(name) {
            let Some(k) = col[0].as_str() else { continue };
            if k == "extra" {
                if let Some(obj) = row[k].as_object() {
                    for (field, v) in obj {
                        if !v.is_null() {
                            out.insert(field.clone());
                        }
                    }
                }
            } else if !row[k].is_null() {
                out.insert(k.to_owned());
            }
        }
    }
    out
}
fn diff(app: &App, a: &Batch, b: &Batch) -> V {
    let mut rows = vec![];
    for name in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        let x = fields(app, name, a);
        let y = fields(app, name, b);
        let mut changed = BTreeSet::new();
        let mut matched = 0;
        if let (Some(left), Some(right)) = (a.get(name), b.get(name)) {
            for (k, v) in left {
                if let Some(w) = right.get(k) {
                    matched += 1;
                    for field in x.intersection(&y) {
                        let read = |r: &V| {
                            if !r[field].is_null() {
                                r[field].clone()
                            } else {
                                r["extra"][field].clone()
                            }
                        };
                        let (l, r) = (read(v), read(w));
                        if !l.is_null()
                            && !r.is_null()
                            && l != r
                            && !(l.is_number() && l.as_f64() == r.as_f64())
                        {
                            changed.insert(field.clone());
                        }
                    }
                }
            }
        }
        rows.push(json!({"series":name,"connect":a.get(name).map_or(0,|m|m.len()),"personal":b.get(name).map_or(0,|m|m.len()),"matched":matched,"missing":x.difference(&y).collect::<Vec<_>>(),"added":y.difference(&x).collect::<Vec<_>>(),"changed":changed}));
    }
    json!(rows)
}

pub(crate) async fn action(app: &App, body: &V) -> Result<Json<V>, StatusCode> {
    use StatusCode as S;
    let action = body["action"].as_str().unwrap_or("connect");
    let mobile = std::path::Path::new(FILE).is_file();
    let existing = saved();
    if action == "connect" && (mobile || existing) {
        return Err(S::CONFLICT);
    }
    if action == "mobile" && existing && mobile {
        fs::remove_file(KEYFILE).map_err(|_| S::INTERNAL_SERVER_ERROR)?;
        app.wake.notify_one();
        return Ok(Json(json!({"connected":true})));
    }
    if !matches!(action, "connect" | "compare" | "activate")
        || (action == "compare" && !mobile)
        || (action == "activate" && !existing && !mobile)
    {
        return Err(S::BAD_REQUEST);
    }
    let mut auth = if action == "compare" && existing {
        active().map_err(|_| S::INTERNAL_SERVER_ERROR)?
    } else {
        let key = body["apiKey"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 2048 && s.bytes().all(|b| b.is_ascii_graphic()))
            .ok_or(S::BAD_REQUEST)?;
        exchange(app, key).await?
    };
    auth["temporary"] = json!(true);
    let mut personal = Garmin { app, auth };
    let profile = personal
        .raw("userprofile-service/userprofile/settings")
        .await
        .map_err(|_| S::BAD_GATEWAY)?;
    let user = profile["displayName"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or(S::BAD_GATEWAY)?
        .to_owned();
    if existing && active().map_err(|_| S::INTERNAL_SERVER_ERROR)?["user"] != user {
        return Err(S::UNPROCESSABLE_ENTITY);
    }
    if mobile && (!existing || action == "compare") {
        let mut legacy = Garmin {
            app,
            auth: serde_json::from_slice(&fs::read(FILE).map_err(|_| S::INTERNAL_SERVER_ERROR)?)
                .map_err(|_| S::INTERNAL_SERVER_ERROR)?,
        };
        legacy.auth["readOnly"] = json!(true);
        let profile = legacy
            .get("userprofile-service/socialProfile")
            .await
            .map_err(|_| S::FAILED_DEPENDENCY)?;
        if profile["displayName"] != user {
            return Err(S::UNPROCESSABLE_ENTITY);
        }
        if action == "compare" {
            let date = body["date"]
                .as_str()
                .and_then(|d| d.parse::<chrono::NaiveDate>().ok())
                .filter(|d| {
                    *d <= Utc::now().with_timezone(&Amsterdam).date_naive()
                        && d.to_string().len() == 10
                })
                .ok_or(S::BAD_REQUEST)?
                .to_string();
            let (mut a, mut b) = (Batch::new(), Batch::new());
            legacy
                .day(&date, &user, &mut a, true)
                .await
                .map_err(|_| S::FAILED_DEPENDENCY)?;
            personal
                .day(&date, &user, &mut b, true)
                .await
                .map_err(|_| S::BAD_GATEWAY)?;
            return Ok(Json(
                json!({"date":date,"rows":diff(app,&a,&b),"fitWarning":personal.auth["fitWarning"]==true}),
            ));
        }
    }
    personal.auth.as_object_mut().unwrap().remove("temporary");
    personal.auth["user"] = json!(user);
    if let Some(date) = body["expires"].as_str().filter(|s| !s.is_empty()) {
        let expires = date
            .parse::<chrono::NaiveDate>()
            .map_err(|_| S::BAD_REQUEST)?;
        personal.auth["expires"] = json!(expires);
    }
    login::persist(KEYFILE.as_ref(), &personal.auth, existing)
        .map_err(|_| S::INTERNAL_SERVER_ERROR)?;
    app.wake.notify_one();
    Ok(Json(json!({"connected":true})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_non_fit_files_without_writing_samples() {
        assert!(decode_fit(b"<html>not an activity</html>".to_vec(), json!({}), 0).is_err());
    }
    #[test]
    fn reads_zipped_fit_records_and_laps() {
        // Two FIT definitions and their records, with a little-endian FIT header.
        let mut bytes = vec![0x40, 0, 0, 20, 0, 3, 253, 4, 0x86, 0, 4, 0x85, 3, 1, 2, 0];
        bytes.extend(1_000_000_000u32.to_le_bytes());
        bytes.extend(1_073_741_824i32.to_le_bytes());
        bytes.push(145);
        bytes.extend([0x41, 0, 0, 19, 0, 2, 2, 4, 0x86, 9, 4, 0x86, 1]);
        bytes.extend(1_000_000_000u32.to_le_bytes());
        bytes.extend(100_000u32.to_le_bytes());
        let data = read_fixture(bytes);
        let point = data["activitygps"].values().next().unwrap();
        assert_eq!(point["latitude"], 90.0);
        assert_eq!(point["heartrate"].as_f64(), Some(145.0));
        assert_eq!(
            data["activitylap"].values().next().unwrap()["distance"].as_f64(),
            Some(1000.)
        );
        assert!(data["activitylap"].values().next().unwrap()["extra"].is_null());
    }
    #[test]
    fn pool_fit_keeps_stroke_and_length_data() {
        let mut bytes = vec![
            0x40, 0, 0, 101, 0, 5, 2, 4, 0x86, 4, 4, 0x86, 5, 2, 0x84, 7, 1, 0, 12, 1, 0, 0,
        ];
        bytes.extend(1_000_000_000u32.to_le_bytes());
        bytes.extend(26000u32.to_le_bytes());
        bytes.extend([14, 0, 0, 1]);
        bytes.extend([0x41, 0, 0, 19, 0, 2, 2, 4, 0x86, 7, 4, 0x86, 1]);
        bytes.extend(1_000_000_000u32.to_le_bytes());
        bytes.extend(26000u32.to_le_bytes());
        bytes.extend([0x42, 0, 0, 18, 0, 1, 44, 2, 0x84, 2]);
        bytes.extend(2500u16.to_le_bytes());
        let b = read_fixture(bytes);
        let l = &b["activitylap"].values().next().unwrap()["extra"]["lengths"][0];
        assert_eq!(l["swimStroke"], "freestyle", "{l}");
        assert_eq!(l["distance"].as_f64(), Some(25.));
        assert_eq!(l["totalNumberOfStrokes"], 14);
        assert_eq!(l["duration"].as_f64(), Some(26.));
    }
    fn read_fixture(bytes: Vec<u8>) -> Batch {
        use zip::write::SimpleFileOptions;
        let mut file = vec![12, 0x10, 0, 0];
        file.extend((bytes.len() as u32).to_le_bytes());
        file.extend(b".FIT");
        file.extend(bytes);
        let mut crc = 0u16;
        for byte in &file {
            crc ^= *byte as u16;
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xa001
                } else {
                    crc >> 1
                }
            }
        }
        file.extend(crc.to_le_bytes());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("activity.fit", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&file).unwrap();
        let data = decode_fit(
            zip.finish().unwrap().into_inner(),
            json!({"activityid":"123"}),
            0,
        )
        .unwrap();
        data
    }
}
