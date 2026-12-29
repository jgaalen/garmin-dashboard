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
        json!({"phase":phase,"paused":self.paused,"days":self.days,"end":self.end,"processed":self.processed,"total":total,"activities":self.activities,"current":current,"eta":eta,"retry":if self.done(){0}else{self.retry.max(cooldown().saturating_mul(1000))}})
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
        Some("start") => {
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
            let mut upper = end;
            if let Some(prev) = slot.as_ref() {
                if !prev.done() {
                    return Err(conflict);
                }
                if prev.days > 0 {
                    upper = prev
                        .end
                        .checked_sub_days(Days::new(prev.days))
                        .ok_or(conflict)?;
                    if days > 0 && end - Days::new(days - 1) > upper {
                        return Err(conflict);
                    }
                }
            }
            Job::new(
                end,
                upper,
                days,
                slot.as_ref().map(|j| j.device.as_str()).unwrap_or("Garmin"),
            )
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
    let mut next = job.clone();
    match next.advance(&mut client).await {
        Ok(()) => {
            job = next;
            job.retry = 0;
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
