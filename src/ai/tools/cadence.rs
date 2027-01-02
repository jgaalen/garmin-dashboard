// Aggregate paired pace/cadence readings locally. Each run contributes at
// most one mean per pace band so long runs cannot dominate the comparison.
use super::*;

const STEP: u32 = 15;
const MIN_SAMPLES: usize = 30;
const MIN_RUNS: usize = 3;

#[derive(Default)]
struct Mean {
    n: usize,
    sum: f64,
}
impl Mean {
    fn add(&mut self, x: f64) {
        self.n += 1;
        self.sum += x;
    }
    fn avg(&self) -> f64 {
        self.sum / self.n as f64
    }
}

#[derive(Default)]
struct Run {
    bands: BTreeMap<u32, Mean>,
    cadence: Mean,
    speed: Mean,
}
impl Run {
    fn add(&mut self, speed: f64, spm: f64) {
        let pace = 1000. / speed;
        if !(120.0..720.0).contains(&pace) || !(0.0 < spm && spm <= 300.) {
            return;
        }
        self.speed.add(speed);
        self.cadence.add(spm);
        self.bands
            .entry(pace as u32 / STEP * STEP)
            .or_default()
            .add(spm);
    }
}
#[derive(Default)]
struct Trend {
    bands: BTreeMap<u32, [Mean; 2]>,
    months: BTreeMap<String, (Mean, Mean)>,
    runs: [usize; 2],
    total: usize,
    samples: usize,
}
impl Trend {
    fn record(&mut self, run: Run, day: NaiveDate, split: NaiveDate) {
        self.total += 1;
        if run.cadence.n < MIN_SAMPLES {
            return;
        }
        self.samples += run.cadence.n;
        let half = usize::from(day >= split);
        self.runs[half] += 1;
        let (cadence, pace) = self
            .months
            .entry(day.format("%Y-%m").to_string())
            .or_default();
        cadence.add(run.cadence.avg());
        pace.add(1000. / run.speed.avg());
        for (band, mean) in run.bands {
            if mean.n >= MIN_SAMPLES {
                self.bands.entry(band).or_default()[half].add(mean.avg());
            }
        }
    }
    fn result(self, start: NaiveDate, end: NaiveDate, split: NaiveDate) -> V {
        let mut matched = vec![];
        let (mut change, mut weight) = (0., 0);
        for (pace, [early, late]) in self.bands {
            let n = early.n.min(late.n);
            if n < MIN_RUNS {
                continue;
            }
            let delta = late.avg() - early.avg();
            change += delta * n as f64;
            weight += n;
            matched.push(json!([
                pace,
                early.n,
                late.n,
                rounded(early.avg()),
                rounded(late.avg()),
                rounded(delta)
            ]));
        }
        let months = self
            .months
            .into_iter()
            .map(|(month, (cad, pace))| {
                json!([month, cad.n, rounded(cad.avg()), rounded(pace.avg())])
            })
            .collect::<Vec<_>>();
        json!({
            "metric":"running_cadence_spm","start":start,"end":end,"second_half_starts":split,
            "count":self.runs.iter().sum::<usize>(),"runs_found":self.total,"runs_used_by_half":self.runs,"samples":self.samples,
            "method":"Steps/min from paired track samples at 120 to <720 sec/km. Split by date. Equal weight per run within each 15 sec/km band, at least 30 samples per run in that band and 3 runs per half. Overall change weights bands by the smaller run count. Runs may occur in multiple bands. Null means insufficient overlap. Descriptive only.",
            "change_at_matched_pace_spm":if weight>0 {Some(rounded(change/weight as f64))} else {None},
            "band_columns":["from_sec_per_km","early_runs","late_runs","early_spm","late_spm","delta_spm"],"bands":matched,
            "monthly_columns":["month","runs","mean_spm","mean_sec_per_km_unadjusted"],"monthly":months
        })
    }
}

pub(super) async fn trend(app: &App, a: &V) -> Result<V> {
    let end = if a["end"].is_null() {
        date(&json!("today"))?
    } else {
        date(&a["end"])?
    };
    let start = if a["start"].is_null() {
        end - Days::new(364)
    } else {
        date(&a["start"])?
    };
    let days = (end - start).num_days() + 1;
    ensure!(
        (2..=366).contains(&days),
        "Choose 2 to 366 days for running cadence."
    );
    let split = start + Days::new((days / 2) as u64);
    let summaries = query(app, "activitysummary", bounds(start, end)?).await?;
    let cols = app.cols("activitysummary");
    let track = app.cols("activitygps");
    let mut seen = std::collections::HashSet::new();
    let mut trend = Trend::default();
    for ((t, id), row) in summaries.into_iter().rev() {
        let sport = val(cols, &row, "activitytype")
            .and_then(V::as_str)
            .unwrap_or_default();
        if sport != "running" && !sport.ends_with("_running") {
            continue;
        }
        let duration = val(cols, &row, "elapsedduration")
            .and_then(V::as_f64)
            .unwrap_or_default();
        if !include_session(&mut seen, &id, duration) {
            continue;
        }
        let mut run = Run::default();
        // Keep memory bounded, even for ultra-distance runs.
        let stop = t + (duration.min(86400.) as i64 + 2) * 1_000_000_000;
        let mut from = t;
        while from < stop {
            let until = stop.min(from + 3600_000_000_000);
            for ((_, key), point) in query(app, "activitygps", (from, until)).await? {
                if key != id {
                    continue;
                }
                let number = |k| val(track, &point, k).and_then(V::as_f64);
                // Same field precedence and units as normalizeCadence in the dashboard.
                let spm = number("DoubleCadence").or_else(|| {
                    Some(2. * (number("cadence")? + number("fractional_cadence").unwrap_or(0.)))
                });
                if let (Some(speed), Some(spm)) = (number("speed"), spm) {
                    run.add(speed, spm)
                }
            }
            from = until;
        }
        trend.record(run, local(t).date_naive(), split);
    }
    Ok(trend.result(start, end, split))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_like_paces_without_weighting_long_runs_more() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let split = start + Days::new(10);
        let mut trend = Trend::default();
        for (day, base) in [(start, 160.), (split, 164.)] {
            for i in 0..3 {
                let mut run = Run::default();
                for _ in 0..(i + 1) * 30 {
                    run.add(3.2, base + i as f64)
                }
                run.add(0., 100.);
                run.add(3.2, 0.);
                if day == split {
                    for _ in 0..60 {
                        run.add(4., 190.)
                    }
                }
                trend.record(run, day, split);
            }
        }
        trend.record(Run::default(), start, split);
        let out = trend.result(start, split + Days::new(9), split);
        assert_eq!(out["change_at_matched_pace_spm"], 4.);
        assert_eq!(out["bands"], json!([[300, 3, 3, 161., 165., 4.]]));
        assert_eq!(out["count"], 6);
        assert_eq!(out["runs_found"], 7);
        assert!(
            Trend::default().result(start, split, split)["change_at_matched_pace_spm"].is_null()
        );
    }
}
