mod cadence;
use super::*;
use chrono::{Datelike, Days, NaiveDate, TimeZone};
use chrono_tz::Europe::Amsterdam;
use std::collections::BTreeMap;

const SERIES: &[(&str, &str, &str)] = &[
    (
        "daily",
        "dailystats",
        "totalsteps restingheartrate maxheartrate minheartrate totaldistancemeters activekilocalories bmrkilocalories floorsascended moderateintensityminutes vigorousintensityminutes bodybatteryhighestvalue bodybatterylowestvalue averagespo2 stressduration averageStressLevel bodyBatteryMostRecentValue totalKilocalories",
    ),
    (
        "sleep",
        "sleepsummary",
        "sleepscore sleeptimeseconds deepsleepseconds remsleepseconds lightsleepseconds awakesleepseconds restingheartrate avgovernighthrv avgsleepstress averagerespirationvalue averagespo2value avgskintempdeviationc",
    ),
    (
        "training",
        "supplement",
        "score recoveryTime acuteLoad hrvWeeklyAverage dailyTrainingLoadAcute dailyTrainingLoadChronic dailyAcuteChronicWorkloadRatio endurancescore hillscore trainingStatus weeklyTrainingLoad fitnessTrend",
    ),
    ("weight", "bodycomposition", "weight"),
    (
        "fitness_age",
        "fitnessage",
        "fitnessage achievablefitnessage",
    ),
    ("vo2_max", "vo2_max", "vo2_max_value"),
    (
        "predictions",
        "racepredictions",
        "time5k time10k timehalfmarathon timemarathon",
    ),
    ("heart_rate", "heartrateintraday", "heartrate"),
    ("hrv", "hrv_intraday", "hrvvalue"),
    ("stress", "stressintraday", "stresslevel"),
    ("body_battery", "bodybatteryintraday", "bodybatterylevel"),
    ("respiration", "breathingrateintraday", "breathingrate"),
    ("steps", "stepsintraday", "stepscount"),
    (
        "sleep_samples",
        "sleepintraday",
        "sleepstagelevel sleepstageseconds heartrate hrvdata stressvalue bodybattery spo2reading respirationvalue sleepmovementactivitylevel",
    ),
    (
        "workout_samples",
        "activitygps",
        "heartrate altitude distance speed power cadence temperature durationseconds",
    ),
    (
        "laps",
        "activitylap",
        "index avg_hr avg_power avg_speed distance elapsed_time calories avg_temperature",
    ),
];
const SUMMARY: &str = "distance elapsedduration movingduration averagehr maxhr averagespeed maxspeed calories elevationgain elevationloss lapcount hrtimeinzone_1 hrtimeinzone_2 hrtimeinzone_3 hrtimeinzone_4 hrtimeinzone_5 activitytrainingload aerobictrainingeffect anaerobictrainingeffect vo2maxvalue averagePower averageRunningCadenceInStepsPerMinute normalizedPower averageStrideLength";
const UNITS: &str = "Europe/Amsterdam. Distance and elevation in m, time/durations and race predictions in seconds, speed m/s, HR bpm, HRV ms, weight g, power W. Stats count recorded values only.";
fn spec(name: &str, desc: &str, props: V, required: &[&str]) -> V {
    json!({"name":name,"description":desc,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}})
}
pub(super) fn definitions() -> Vec<V> {
    let dates = json!({"start":{"type":"string","description":"Inclusive YYYY-MM-DD or all"},"end":{"type":"string","description":"Inclusive YYYY-MM-DD or today"}});
    let mut workouts = dates.clone();
    workouts["sport"] =
        json!({"type":"string","description":"Exact sport key e.g. running. Omit for all sports."});
    workouts["group"] = json!({"type":"string","enum":["sessions","day","week","month","year"],"description":"Defaults to sessions. Other values aggregate the filtered activities by period (100 per page)."});
    workouts["activity_id"] =
        json!({"type":"string","description":"Optional exact ID for a full workout summary."});
    workouts["offset"] = json!({"type":"integer","minimum":0});
    let mut series = dates.clone();
    series["series"] =
        json!({"type":"string","enum":SERIES.iter().map(|s|s.0).collect::<Vec<_>>()});
    series["metric"] =
        json!({"type":"string","description":"Metric from list_metrics. Defaults to first field."});
    series["group"] = json!({"type":"string","enum":["summary","month","week","day","hour","raw"]});
    series["activity_id"] = json!({"type":"string","description":"Required for workout_samples or laps. Use the activity date."});
    series["offset"] = json!({"type":"integer","minimum":0});
    let id = json!({"type":"string"});
    vec![
        spec(
            "list_metrics",
            "Discover recorded metric names and units. First metric per series is the default.",
            json!({}),
            &[],
        ),
        spec(
            "list_activities",
            "Full interval totals by sport plus newest 20 sessions per page. For all history use start=all and end=today. Times in seconds, distance m.",
            workouts,
            &["start", "end"],
        ),
        spec(
            "compare_activities",
            "Get full summaries and B minus A deltas for two workout IDs.",
            json!({"a":id,"b":id}),
            &["a", "b"],
        ),
        spec(
            "running_cadence_trend",
            "Use once for running cadence vs pace, speed or tempo over time. Scans all runs locally, returning monthly averages and first vs second half cadence in matching pace bands. Omit dates for the last 365 days. Maximum 366 days. Do not query individual tracks for this.",
            dates,
            &[],
        ),
        spec(
            "get_metrics",
            "Query a metric with count, mean, min, max and sum. Default summary. Group by month, week, day, hour or raw (100/page). Daily series allow all history. Continuous and sleep samples max 31 days, workout_samples and laps max 3 days. Use list_metrics for fields.",
            series,
            &["series", "start", "end"],
        ),
    ]
}
fn date(v: &V) -> Result<NaiveDate> {
    let d = match v.as_str().context("expected date")? {
        "today" => Utc::now().with_timezone(&Amsterdam).date_naive(),
        "all" => NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(),
        s => s.parse().context("expected YYYY-MM-DD")?,
    };
    ensure!((1970..=2200).contains(&d.year()), "date out of range");
    Ok(d)
}
fn bounds(start: NaiveDate, end: NaiveDate) -> Result<(i64, i64)> {
    ensure!(start <= end, "end precedes start");
    let midnight = |d: NaiveDate| {
        Amsterdam
            .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
            .single()
            .and_then(|d| d.timestamp_nanos_opt())
            .context("invalid midnight")
    };
    Ok((midnight(start)?.max(0), midnight(end + Days::new(1))?))
}
fn local(t: i64) -> chrono::DateTime<chrono_tz::Tz> {
    chrono::DateTime::from_timestamp_nanos(t).with_timezone(&Amsterdam)
}
fn val<'a>(cols: &[V], row: &'a [V], key: &str) -> Option<&'a V> {
    if let Some(i) = db::ix(cols, key) {
        row.get(i)
    } else {
        row.get(db::ix(cols, "extra")?)?.get(key)
    }
}
fn rounded(v: f64) -> f64 {
    (v * 1000.).round() / 1000.
}
#[derive(Default)]
struct Stats {
    n: usize,
    total: f64,
    min: f64,
    max: f64,
}
impl Stats {
    fn add(&mut self, v: f64) {
        if self.n == 0 {
            self.min = v;
            self.max = v;
        }
        self.min = self.min.min(v);
        self.max = self.max.max(v);
        self.total += v;
        self.n += 1;
    }
    fn value(&self) -> V {
        if self.n == 0 {
            return json!({"count":0});
        }
        json!({"count":self.n,"mean":rounded(self.total/self.n as f64),"min":rounded(self.min),"max":rounded(self.max),"sum":rounded(self.total)})
    }
}
fn page(items: Vec<V>, offset: usize, size: usize) -> V {
    let len = items.len();
    let more = offset.saturating_add(size);
    json!({"items":items.into_iter().skip(offset).take(size).collect::<Vec<_>>(),"next_offset":if more<len{Some(more)}else{None}})
}
async fn query(
    app: &App,
    table: &str,
    range: (i64, i64),
) -> Result<BTreeMap<(i64, String), db::Row>> {
    let rows = app
        .read(table, range.0, range.1)
        .await
        .map_err(|_| anyhow::anyhow!("Data unavailable"))?;
    Ok(db::latest(rows, app.cols(table)))
}
// Match the dashboard picker. Imported histories may include a second
// timestamp for the same workout with no duration or metrics.
fn include_session(seen: &mut std::collections::HashSet<String>, id: &str, seconds: f64) -> bool {
    seconds > 0. && !id.is_empty() && seen.insert(id.to_owned())
}
async fn workouts(app: &App, name: &str, a: &V, offset: usize) -> Result<V> {
    let compare = name == "compare_activities";
    let (start, end) = if compare {
        (date(&json!("all"))?, date(&json!("today"))?)
    } else {
        (date(&a["start"])?, date(&a["end"])?)
    };
    let rows = query(app, "activitysummary", bounds(start, end)?).await?;
    let cols = app.cols("activitysummary");
    let mut sessions = Vec::new();
    let mut periods: BTreeMap<String, (usize, f64, f64, f64)> = BTreeMap::new();
    let group = a["group"].as_str().unwrap_or("sessions");
    let mut totals: BTreeMap<String, (usize, f64, f64, f64)> = BTreeMap::new();
    let mut pair = json!({});
    let mut seen = std::collections::HashSet::new();
    for ((t, id), row) in rows.into_iter().rev() {
        let sport = val(cols, &row, "activitytype")
            .and_then(V::as_str)
            .unwrap_or("other");
        if a["activity_id"].as_str().is_some_and(|wanted| wanted != id) {
            continue;
        }
        if compare && a["a"] != id && a["b"] != id {
            continue;
        }
        if a["sport"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case(sport))
        {
            continue;
        }
        let num = |key| val(cols, &row, key).and_then(V::as_f64).unwrap_or_default();
        if !include_session(&mut seen, &id, num("elapsedduration")) {
            continue;
        }
        let add = |total: &mut (usize, f64, f64, f64)| {
            total.0 += 1;
            total.1 += num("distance");
            total.2 += num("elapsedduration");
            total.3 += num("elevationgain");
        };
        add(totals.entry(sport.to_owned()).or_default());
        if group != "sessions" {
            let period = local(t)
                .format(match group {
                    "year" => "%Y",
                    "month" => "%Y-%m",
                    "week" => "%G-W%V",
                    _ => "%F",
                })
                .to_string();
            add(periods.entry(period).or_default());
            continue;
        }
        if !compare && sessions.len() >= offset.saturating_add(20) {
            continue;
        }
        let mut item = json!({"id":id,"sport":sport,"start":local(t).to_rfc3339()});
        let keys = if compare || a["activity_id"].is_string() {
            SUMMARY
        } else {
            "distance elapsedduration averagehr averagespeed calories elevationgain"
        };
        for k in keys.split_whitespace() {
            if let Some(v) = val(cols, &row, k).and_then(V::as_f64) {
                item[k] = json!(rounded(v));
            }
        }
        if num("averagespeed") > 0. {
            item["seconds_per_km"] = json!(rounded(1000. / num("averagespeed")));
        }
        if compare {
            pair[if a["a"] == id { "a" } else { "b" }] = item
        } else {
            sessions.push(item)
        }
    }
    if compare {
        ensure!(
            pair["a"].is_object() && pair["b"].is_object(),
            "choose two different known activity IDs"
        );
        let mut delta = json!({});
        for (k, v) in pair["a"].as_object().unwrap() {
            if let (Some(x), Some(y)) = (v.as_f64(), pair["b"][k].as_f64()) {
                delta[k] = json!(rounded(y - x));
            }
        }
        return Ok(json!({"activities":pair,"b_minus_a":delta,"units":UNITS}));
    }
    let count = totals.values().map(|t| t.0).sum::<usize>();
    let output = |(n, d, t, h): (usize, f64, f64, f64)| json!({"count":n,"distance_m":rounded(d),"seconds":rounded(t),"ascent_m":rounded(h)});
    let by_sport = totals
        .into_iter()
        .map(|(k, v)| (k, output(v)))
        .collect::<BTreeMap<_, _>>();
    if group != "sessions" {
        let values = page(
            periods
                .into_iter()
                .map(|(period, v)| json!([period, output(v)]))
                .collect(),
            offset,
            100,
        );
        return Ok(
            json!({"count":count,"by_sport":by_sport,"start":start,"end":end,"group":group,"periods":values,"units":UNITS}),
        );
    }
    Ok(
        json!({"count":count,"by_sport":by_sport,"start":start,"end":end,"items":sessions.into_iter().skip(offset).collect::<Vec<_>>(),"next_offset":if offset.saturating_add(20)<count{Some(offset+20)}else{None},"units":UNITS}),
    )
}
pub(super) async fn call(app: &App, name: &str, a: &V) -> Result<V> {
    let spec = definitions()
        .into_iter()
        .find(|v| v["name"] == name)
        .context("unknown tool")?;
    let schema = &spec["inputSchema"];
    for (k, v) in a.as_object().context("expected object")? {
        let prop = &schema["properties"][k];
        ensure!(
            match prop["type"].as_str() {
                Some("integer") => v.as_u64().is_some_and(|i| i <= 10_000_000),
                Some("string") => v.as_str().is_some_and(|s| s.len() <= 96),
                _ => false,
            },
            "invalid tool argument"
        );
        if let Some(choices) = prop["enum"].as_array() {
            ensure!(choices.contains(v), "unsupported value");
        }
    }
    for k in schema["required"].as_array().unwrap() {
        ensure!(
            a.get(k.as_str().unwrap()).is_some(),
            "missing required argument"
        );
    }
    let offset = a["offset"].as_u64().unwrap_or_default() as usize;
    match name {
        "running_cadence_trend" => return cadence::trend(app, a).await,
        "list_metrics" => {
            return Ok(
                json!({"units":UNITS,"today":local(Utc::now().timestamp_nanos_opt().unwrap()).date_naive(),"metrics":SERIES.iter().map(|s|(s.0,s.2)).collect::<BTreeMap<_,_>>() }),
            );
        }
        "list_activities" | "compare_activities" => return workouts(app, name, a, offset).await,
        _ => {}
    }
    let &(series, table, keys) = SERIES
        .iter()
        .find(|s| s.0 == a["series"])
        .context("unknown series")?;
    let metric = a["metric"]
        .as_str()
        .unwrap_or_else(|| keys.split_whitespace().next().unwrap());
    ensure!(
        keys.split_whitespace().any(|k| k == metric),
        "unknown metric, use list_metrics"
    );
    let (start, end) = (date(&a["start"])?, date(&a["end"])?);
    let range = bounds(start, end)?;
    let track = matches!(series, "workout_samples" | "laps");
    if track {
        ensure!(
            a["activity_id"].is_string() && (end - start).num_days() < 3,
            "provide activity_id and at most 3 dates"
        );
    } else if table.ends_with("intraday") {
        ensure!(
            (end - start).num_days() < 31,
            "query up to 31 continuous days at once"
        );
    }
    let group = a["group"].as_str().unwrap_or("summary");
    let mut stats = Stats::default();
    let (mut min_at, mut max_at) = (None, None);
    let mut groups: BTreeMap<String, Stats> = BTreeMap::new();
    let mut raw = vec![];
    let cols = app.cols(table);
    for ((t, id), row) in query(app, table, range).await? {
        if track && id != a["activity_id"] || table == "supplement" && id != "training" {
            continue;
        }
        let Some(v) = val(cols, &row, metric).and_then(V::as_f64) else {
            continue;
        };
        if v < 0.
            && !matches!(
                metric,
                "altitude"
                    | "temperature"
                    | "avgskintempdeviationc"
                    | "fitnessTrend"
                    | "durationseconds"
            )
        {
            continue;
        }
        if stats.n == 0 || v < stats.min {
            min_at = Some(local(t).to_rfc3339())
        }
        if stats.n == 0 || v > stats.max {
            max_at = Some(local(t).to_rfc3339())
        }
        stats.add(v);
        let dt = local(t);
        let key = match group {
            "raw" => {
                if stats.n > offset && raw.len() < 100 {
                    raw.push(json!([dt.to_rfc3339(), rounded(v)]));
                }
                continue;
            }
            "month" => dt.format("%Y-%m").to_string(),
            "week" => dt.format("%G-W%V").to_string(),
            "day" => dt.date_naive().to_string(),
            "hour" => dt.format("%F %H:00 %:z").to_string(),
            _ => continue,
        };
        groups.entry(key).or_default().add(v);
    }
    let values = if group == "raw" {
        json!({"items":raw,"next_offset":if offset+100<stats.n{Some(offset+100)}else{None}})
    } else {
        page(
            groups
                .into_iter()
                .map(|(k, s)| json!([k, s.value()]))
                .collect(),
            offset,
            100,
        )
    };
    Ok(
        json!({"series":series,"metric":metric,"start":start,"end":end,"units":UNITS,"summary":stats.value(),"min_at":min_at,"max_at":max_at,"group":group,"values":values}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_midnight_includes_local_dst_days() {
        for (s, hours) in [("2026-03-29", 23), ("2026-10-25", 25)] {
            let d = date(&json!(s)).unwrap();
            let (from, to) = bounds(d, d).unwrap();
            assert_eq!(to - from, hours * 3600_000_000_000);
            assert_eq!(local(to - 1).date_naive(), d);
        }
    }
    #[test]
    fn metrics_are_curated_and_read_only() {
        let schema: V = serde_json::from_str(include_str!("../../schema.json")).unwrap();
        for (_, table, fields) in SERIES {
            assert!(schema["tables"][table].is_array());
            for k in fields.split_whitespace() {
                assert!(!matches!(
                    k,
                    "extra"
                        | "longitude"
                        | "latitude"
                        | "description"
                        | "device"
                        | "locationname"
                        | "activityname"
                ));
            }
        }
        assert_eq!(definitions().len(), 5);
    }
    #[test]
    fn counts_only_one_complete_summary_per_workout() {
        let mut seen = std::collections::HashSet::new();
        assert!(!include_session(&mut seen, "123", 0.));
        assert!(include_session(&mut seen, "123", 60.));
        assert!(!include_session(&mut seen, "123", 60.));
        assert!(include_session(&mut seen, "124", 60.));
    }
    #[test]
    fn empty_stats_and_paging() {
        let mut s = Stats::default();
        assert_eq!(s.value(), json!({"count":0}));
        s.add(0.);
        s.add(3.);
        assert_eq!(s.value()["mean"], 1.5);
        assert_eq!(page(vec![json!(0), json!(1)], 0, 1)["next_offset"], 1);
        assert!(page(vec![json!(0), json!(1)], 1, 1)["next_offset"].is_null());
    }
}
