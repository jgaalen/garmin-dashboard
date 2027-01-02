// The live watermark belongs to the newest upload. Backfill has a separate
// durable cursor and never moves that watermark backwards.
use super::*;
use axum::http::HeaderMap;
use chrono::{Days, NaiveDate as Date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
const FILE_JOB: &str = "/data/session/history.json";
const CHECKPOINT: &str = "/data/session/checkpoint";
const EPOCH: Date = Date::from_ymd_opt(1970, 1, 1).unwrap();

#[derive(Clone, Serialize, Deserialize)]
enum Stage {
    Activities,
    Weight,
    Weekly,
    Days,
    Complete,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Job {
    stage: Stage,
    #[serde(default)]
    training_only: bool,
    #[serde(default)]
    swim: Option<(i64, i64, String)>,
    #[serde(default)]
    calendar_scan: bool,
    #[serde(default)]
    training_found: usize,
    #[serde(default)]
    last_full: Option<(Date, u64)>,
    days: u64,
    end: Date,
    upper: Date,
    through: Date,
    dates: BTreeSet<Date>,
    processed: usize,
    activities: usize,
    paused: bool,
    retry: i64,
    elapsed_ms: u64,
    samples: u64,
    device: String,
    #[serde(skip)]
    user: Option<String>,
}
impl Job {
    fn new(end: Date, upper: Date, days: u64, device: &str) -> Self {
        let mut job = Self {
            stage: Stage::Activities,
            training_only: false,
            swim: None,
            calendar_scan: false,
            training_found: 0,
            last_full: None,
            days,
            end,
            upper,
            through: upper,
            dates: BTreeSet::new(),
            processed: 0,
            activities: 0,
            paused: false,
            retry: 0,
            elapsed_ms: 0,
            samples: 0,
            device: device.into(),
            user: None,
        };
        if days > 0 {
            let first = end
                .checked_sub_days(Days::new(days - 1))
                .unwrap_or(EPOCH)
                .max(EPOCH);
            if first <= upper {
                job.dates
                    .extend(first.iter_days().take_while(|d| *d <= upper));
            }
            job.ready();
        }
        job
    }
    fn full_window(&self) -> Option<(Date, u64)> {
        if self.training_only || self.swim.is_some() {
            self.last_full
        } else {
            Some((self.end, self.days))
        }
    }
    async fn training_window(&mut self, app: &App) -> Result<()> {
        let until =
            (self.end.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() + 86400) * 1_000_000_000;
        let mut first = self.end;
        if self.days == 0 {
            for table in [
                "dailystats",
                "activitysummary",
                "racepredictions",
                "supplement",
                "vo2_max",
            ] {
                let rows = app.read(table, 0, until).await?;
                if let Some(t) = rows
                    .iter()
                    .filter_map(|row| row.first()?.as_i64())
                    .filter(|t| *t > 0)
                    .min()
                {
                    first = first.min(
                        chrono::DateTime::from_timestamp_nanos(t)
                            .with_timezone(&Amsterdam)
                            .date_naive(),
                    );
                }
            }
        } else {
            first = self
                .end
                .checked_sub_days(Days::new(self.days - 1))
                .unwrap_or(EPOCH)
                .max(EPOCH);
        }
        let start = first
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_nanos_opt()
            .context("invalid start")?;
        let rows = app.read("supplement", start, until).await?;
        self.missing_training(first, rows, app.cols("supplement"));
        Ok(())
    }
    fn missing_training(&mut self, first: Date, training: Vec<Row>, cols: &[V]) {
        self.training_only = true;
        self.calendar_scan = true;
        // Training can exist on days without activity or wellness summaries.
        self.dates = first.iter_days().take_while(|d| *d <= self.end).collect();
        let measurement = ix(cols, "measurement");
        for r in training {
            if measurement.and_then(|i| r.get(i)).and_then(V::as_str) == Some("training")
                && let Some(t) = r.first().and_then(V::as_i64)
            {
                self.dates
                    .remove(&chrono::DateTime::from_timestamp_nanos(t).date_naive());
            }
        }
        self.ready();
    }
    fn ready(&mut self) {
        self.stage = if self.dates.is_empty() {
            Stage::Complete
        } else {
            Stage::Days
        };
    }
    fn done(&self) -> bool {
        matches!(self.stage, Stage::Complete)
    }
    fn record(&mut self, activities: usize, ms: u64) {
        self.dates.pop_last();
        self.processed += 1;
        self.activities += activities;
        self.elapsed_ms += ms;
        self.samples += 1;
        self.ready();
    }
    fn report(&self) -> V {
        let total = self.processed + self.dates.len();
        let phase = match self.stage {
            Stage::Complete => "complete",
            Stage::Days => "importing",
            _ => "discovering",
        };
        let eta = if self.samples > 0 && phase == "importing" {
            Some(((self.elapsed_ms / self.samples + 2000) * self.dates.len() as u64) / 1000)
        } else {
            None
        };
        let current = match self.stage {
            Stage::Days => self.dates.last().copied(),
            Stage::Complete => None,
            _ => Some(self.through),
        };
        json!({"swim":self.swim.as_ref().map(|s|s.0.to_string()),"trainingOnly":self.training_only,"trainingFound":self.training_found,"phase":phase,"paused":self.paused,"days":self.days,"end":self.end,"processed":self.processed,"total":total,"activities":self.activities,"current":current,"eta":eta,"retry":if self.done(){0}else{self.retry.max(cooldown().saturating_mul(1000))}})
    }
    fn persist(&self) -> Result<()> {
        let path = format!("{FILE_JOB}.tmp");
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.sync_all()?;
        fs::rename(path, FILE_JOB)?;
        Ok(())
    }
    // Query activity dates independently of watch ownership. Old imported
    // workouts can predate the first wellness summary by many years.
    fn older_activities(&mut self, rows: &[V]) -> Result<()> {
        let mut oldest = self.through;
        for row in rows {
            let day = row["startTimeLocal"]
                .as_str()
                .and_then(|s| s.get(..10))
                .and_then(|s| s.parse::<Date>().ok())
                .or_else(|| {
                    chrono::DateTime::from_timestamp_millis(ms(&row["startTimeGMT"]))
                        .map(|d| d.with_timezone(&Amsterdam).date_naive())
                        .filter(|d| *d > EPOCH)
                })
                .context("invalid activity date")?;
            ensure!(day <= self.through, "unexpected activity date");
            self.dates.insert(day);
            oldest = oldest.min(day);
        }
        if rows.is_empty() || oldest <= EPOCH {
            self.stage = Stage::Weight;
            self.through = self.upper;
        } else {
            self.through = oldest.pred_opt().unwrap();
        }
        Ok(())
    }
    fn weekly(&mut self, rows: &[V]) -> Result<()> {
        let first = (self.through - Days::new(363)).max(EPOCH);
        for week in rows {
            let begin = week["calendarDate"]
                .as_str()
                .context("missing week")?
                .parse::<Date>()?;
            for i in 0..7 {
                let day = begin + Days::new(i);
                if day >= EPOCH && day <= self.upper {
                    self.dates.insert(day);
                }
            }
        }
        if first == EPOCH {
            self.ready()
        } else {
            self.through = first.pred_opt().unwrap()
        }
        Ok(())
    }
    async fn advance(&mut self, client: &mut Garmin<'_>) -> Result<()> {
        match self.stage {
            Stage::Activities => {
                let data=client.get(&format!("activitylist-service/activities/search/activities?endDate={}&start=0&limit=100",self.through)).await?;
                self.older_activities(if data.is_null() {
                    &[]
                } else {
                    data.as_array().context("missing activity index")?
                })?;
            }
            Stage::Weight => {
                let data = client
                    .get(&format!(
                        "weight-service/weight/range/{EPOCH}/{}?includeAll=true",
                        self.upper
                    ))
                    .await?;
                for entry in list(&data["dailyWeightSummaries"]) {
                    if let Some(day) = entry["summaryDate"]
                        .as_str()
                        .and_then(|v| v.parse::<Date>().ok())
                        .filter(|d| *d <= self.upper)
                    {
                        self.dates.insert(day);
                    }
                }
                self.stage = Stage::Weekly;
            }
            Stage::Weekly if client.personal() => {
                let first = (self.through - Days::new(363)).max(EPOCH);
                let data = client
                    .raw(&format!(
                        "usersummary-service/v2/dailysummaries?startDate={first}&endDate={}",
                        self.through
                    ))
                    .await?;
                ensure!(
                    data.is_null() || data["data"].is_array(),
                    "missing daily index"
                );
                for v in list(&data["data"]) {
                    if v["includesActivityData"] == false && v["includesWellnessData"] == false {
                        continue;
                    }
                    if let Some(d) = v["calendarDate"]
                        .as_str()
                        .and_then(|s| s.parse::<Date>().ok())
                        .filter(|d| *d >= first && *d <= self.through)
                    {
                        self.dates.insert(d);
                    }
                }
                if first == EPOCH {
                    self.ready()
                } else {
                    self.through = first.pred_opt().unwrap()
                }
            }
            Stage::Weekly => {
                let data = client
                    .get(&format!(
                        "usersummary-service/stats/steps/weekly/{}/52",
                        self.through
                    ))
                    .await?;
                self.weekly(if data.is_null() {
                    &[]
                } else {
                    data.as_array().context("missing wellness index")?
                })?;
            }
            Stage::Days => {
                let start = std::time::Instant::now();
                let day = self.dates.last().context("empty import queue")?.to_string();
                if let Some((id, t, sport)) = &self.swim {
                    // Re-read only this activity, without moving the history cursor.
                    let tags =
                        json!({"activityid":id.to_string(),"activity_id":id,"activityname":sport});
                    let mut batch = Batch::new();
                    if client.personal() {
                        client.fit(*id, &tags, *t, &mut batch).await?;
                    } else {
                        client.laps(*id, &tags, &mut batch).await?;
                    }
                    batch.retain(|name, _| name == "activitylap");
                    let found = !batch.is_empty();
                    client.app.save(batch, &self.device).await?;
                    self.record(found as usize, start.elapsed().as_millis() as u64);
                    return Ok(());
                }
                if self.training_only {
                    ensure!(!client.personal(), "Garmin login required");
                    let mut batch = Batch::new();
                    client.training(&day, &mut batch).await?;
                    let found = !batch.is_empty();
                    client.app.save(batch, &self.device).await?;
                    self.record(0, start.elapsed().as_millis() as u64);
                    if found {
                        self.training_found += 1;
                    }
                    return Ok(());
                }
                if client.personal() {
                    self.user = Some("personal".into())
                } else if self.user.is_none() {
                    let profile = client.get("userprofile-service/socialProfile").await?;
                    self.user = Some(
                        profile["displayName"]
                            .as_str()
                            .context("no profile")?
                            .to_owned(),
                    );
                }
                let mut batch = Batch::new();
                client
                    .day(&day, self.user.as_deref().unwrap(), &mut batch, true)
                    .await?;
                let count = batch.get("activitysummary").map_or(0, |rows| rows.len());
                client.app.save(batch, &self.device).await?;
                self.record(count, start.elapsed().as_millis() as u64);
            }
            Stage::Complete => {}
        }
        Ok(())
    }
}

pub(crate) fn load() -> Result<Option<Job>> {
    match fs::read(FILE_JOB) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(crate) async fn report(app: &App) -> V {
    app.history
        .lock()
        .await
        .as_ref()
        .map(Job::report)
        .unwrap_or(V::Null)
}
pub(super) async fn initial(app: &App, end: Date, device: &str, activities: usize) -> Result<()> {
    let mut slot = app.history.lock().await;
    if slot.is_some() {
        return Ok(());
    }
    let mut job = Job::new(
        end,
        end.pred_opt().context("invalid date")?,
        app.settings.borrow().history,
        device,
    );
    job.processed = 1;
    job.activities = activities;
    job.persist()?;
    *slot = Some(job);
    Ok(())
}
pub(crate) async fn command(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<Json<V>, StatusCode> {
    setup::same_origin(&headers)?;
    let _guard = app.setup.lock().await;
    let mut slot = app.history.lock().await;
    let conflict = StatusCode::CONFLICT;
    let mut job = match body["action"].as_str() {
        Some("swim") => {
            if !app.settings.borrow().polling
                || slot.as_ref().is_some_and(|j| !j.done())
                || !std::path::Path::new(CHECKPOINT).is_file()
            {
                return Err(conflict);
            }
            let bad = StatusCode::BAD_REQUEST;
            let t = body["t"]
                .as_i64()
                .filter(|v| (1..9_000_000_000_000).contains(v))
                .ok_or(bad)?;
            let id = body["id"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|n| *n > 0)
                .ok_or(bad)?;
            let ts = t * 1_000_000;
            let cols = app.cols("activitysummary");
            let rows = app
                .read("activitysummary", ts, ts + 1_000_000)
                .await
                .map_err(|_| StatusCode::BAD_GATEWAY)?;
            let row = latest(rows, cols)
                .remove(&(ts, id.to_string()))
                .ok_or(bad)?;
            let sport = row[ix(cols, "activitytype").ok_or(bad)?]
                .as_str()
                .filter(|s| s.contains("swim"))
                .ok_or(bad)?;
            let day = chrono::DateTime::from_timestamp_millis(t)
                .ok_or(bad)?
                .date_naive();
            let mut j = Job::new(day, day, 1, "Garmin");
            j.last_full = slot.as_ref().and_then(Job::full_window);
            j.swim = Some((id, t, sport.into()));
            j
        }
        Some("start" | "training") => {
            let last = fs::read_to_string(CHECKPOINT)
                .ok()
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|n| *n > 0)
                .ok_or(conflict)?;
            let end = chrono::DateTime::from_timestamp_millis(last)
                .ok_or(conflict)?
                .with_timezone(&Amsterdam)
                .date_naive();
            let days = body["days"]
                .as_u64()
                .filter(|n| *n <= 36500)
                .ok_or(StatusCode::BAD_REQUEST)?;
            if slot.as_ref().is_some_and(|j| !j.done()) {
                return Err(conflict);
            }
            let full = slot.as_ref().and_then(Job::full_window);
            let device = slot.as_ref().map(|j| j.device.as_str()).unwrap_or("Garmin");
            if body["action"] == "training" {
                if personal::saved() || !std::path::Path::new(FILE).is_file() {
                    return Err(conflict);
                }
                let mut j = Job::new(end, end, days, device);
                j.last_full = full;
                j.training_window(&app)
                    .await
                    .map_err(|_| StatusCode::BAD_GATEWAY)?;
                j
            } else {
                let mut upper = end;
                if let Some((previous, span)) = full
                    && span > 0
                {
                    upper = previous.checked_sub_days(Days::new(span)).ok_or(conflict)?;
                    if days > 0 && end - Days::new(days - 1) > upper {
                        return Err(conflict);
                    }
                }
                Job::new(end, upper, days, device)
            }
        }
        Some("pause" | "resume") => {
            let mut j = slot.as_ref().filter(|j| !j.done()).ok_or(conflict)?.clone();
            j.paused = body["action"] == "pause";
            j
        }
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    if job.done() {
        job.paused = false;
    }
    job.persist()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let reply = job.report();
    *slot = Some(job);
    app.wake.notify_one();
    Ok(Json(reply))
}
// Called only between scheduled live polls, so token refresh and database
// writes remain serialized. Never hold the history lock during network I/O.
pub(super) async fn tick(app: &App) -> Result<bool> {
    let now = Utc::now().timestamp_millis();
    let mut job = {
        let guard = app.history.lock().await;
        let Some(job) = guard.as_ref() else {
            return Ok(false);
        };
        if job.done() || job.paused || !std::path::Path::new(CHECKPOINT).exists() {
            return Ok(false);
        }
        if job.retry > now || cooldown() * 1000 > now {
            return Ok(true);
        }
        job.clone()
    };
    let mut client = Garmin {
        app,
        auth: personal::active()?,
    };
    // Older training-only queues considered only dates with a wellness row.
    // Rebuild once on resume, excluding everything already saved.
    if job.training_only && !job.calendar_scan {
        job.training_window(app).await?;
        job.processed = job.training_found;
    }
    let mut next = job.clone();
    match if next.done() {
        Ok(())
    } else {
        next.advance(&mut client).await
    } {
        Ok(()) => {
            job = next;
            job.retry = 0;
        }
        Err(_) if job.swim.is_some() => {
            job.record(0, 0);
            eprintln!("Swim refresh unavailable");
        }
        Err(_) => {
            job.retry = Utc::now().timestamp_millis() + 300000;
            eprintln!("History import waiting to retry the current step");
        }
    }
    let mut guard = app.history.lock().await;
    job.paused = !job.done() && guard.as_ref().is_some_and(|j| j.paused);
    job.persist()?;
    *guard = Some(job);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn date(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn training_only_includes_gaps_and_skips_stored_scores() {
        let end = date("2026-12-29");
        let mut job = Job::new(end, end, 90, "demo");
        job.last_full = Some((end, 14));
        let row = |s: &str, m: &str| vec![json!(ms(&json!(s)) * 1_000_000), json!(m)];
        let cols = vec![json!(["time"]), json!(["measurement"])];
        job.missing_training(
            date("2026-10-01"),
            vec![
                row("2026-12-29T00:00:00Z", "training"),
                row("2026-10-01T00:00:00Z", "weight"),
            ],
            &cols,
        );
        assert_eq!(job.report()["current"], "2026-12-28");
        assert_eq!(job.dates.len(), 89);
        assert!(job.dates.contains(&date("2026-10-01")));
        let mut resumed: Job = serde_json::from_value(json!(job)).unwrap();
        assert!(resumed.calendar_scan);
        while !resumed.done() {
            resumed.record(0, 100);
        }
        assert_eq!(resumed.full_window(), Some((end, 14)));
        assert!(resumed.training_only && resumed.done());
    }
    #[test]
    fn extension_and_restart() {
        let end = date("2024-03-02");
        let mut job = Job::new(end, end - Days::new(2), 4, "demo");
        assert_eq!(job.report()["current"], "2024-02-29");
        assert_eq!(job.report()["total"], 2);
        job.record(3, 1000);
        job.paused = true;
        let mut resumed: Job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
        assert_eq!(resumed.report(), job.report());
        assert_eq!(resumed.report()["current"], "2024-02-28");
        resumed.paused = false;
        resumed.record(1, 200);
        assert!(resumed.done());
        assert_eq!(resumed.activities, 4);
    }

    #[test]
    fn discovery_deduplicates_and_preserves_old_workouts() {
        let end = date("2025-01-03");
        let mut job = Job::new(end, end.pred_opt().unwrap(), 0, "demo");
        let row = json!({"startTimeLocal":"2017-01-29 12:34:56"});
        job.older_activities(&[row.clone(), row]).unwrap();
        assert_eq!(job.through, date("2017-01-28"));
        job.older_activities(&[]).unwrap();
        job.stage = Stage::Weekly;
        job.weekly(&[json!({"calendarDate":"2024-12-30"})]).unwrap();
        while matches!(job.stage, Stage::Weekly) {
            job.weekly(&[]).unwrap();
        }
        assert_eq!(job.report()["total"], 5);
        assert_eq!(job.report()["current"], "2025-01-02");
        assert_eq!(*job.dates.first().unwrap(), date("2017-01-29"));
    }
}
