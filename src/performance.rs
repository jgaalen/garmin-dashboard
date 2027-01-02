// Build compact, per-workout results from local samples. Keep raw tracks off
// the wire when comparing a year of training. No calls to Garmin here.
use super::*;
use db::{ix, latest};
use std::collections::BTreeMap;

pub type Cache = Arc<tokio::sync::Mutex<HashMap<String, V>>>;

#[derive(Default, Clone, Copy)]
struct Mean {
    sum: f64,
    n: usize,
}
impl Mean {
    fn push(&mut self, v: Option<f64>) {
        if let Some(v) = v {
            self.sum += v;
            self.n += 1;
        }
    }
    fn value(self) -> Option<f64> {
        (self.n > 0).then(|| self.sum / self.n as f64)
    }
}
#[derive(Default)]
struct Stats {
    hr: Mean,
    cad: Mean,
    stride: Mean,
    power: Mean,
    speed: Mean,
}
impl Stats {
    fn add(&mut self, p: &Point) {
        self.hr.push(p.hr);
        self.cad.push(p.cad);
        self.stride.push(p.stride);
        self.power.push(p.power);
        self.speed.push(p.speed);
    }
    fn output(&self, min: usize) -> V {
        let mut v = json!({});
        for (k, m) in [
            ("hr", self.hr),
            ("cad", self.cad),
            ("stride", self.stride),
            ("power", self.power),
            ("speed", self.speed),
        ] {
            if m.n >= min {
                v[k] = json!(m.value());
            }
        }
        v
    }
}
#[derive(Default, Clone, Copy)]
struct Point {
    sec: f64,
    hr: Option<f64>,
    cad: Option<f64>,
    stride: Option<f64>,
    speed: Option<f64>,
    power: Option<f64>,
    distance: Option<f64>,
    altitude: Option<f64>,
    position: Option<(f64, f64)>,
}

// Fastest elapsed segment over a fixed distance. Include pauses and
// interpolate the start/end crossing, never bridge a distance reset.
fn fastest(points: &[(f64, f64)], target: f64) -> Option<f64> {
    let mut best = f64::INFINITY;
    let mut left = 0;
    for (right, &(time, dist)) in points.iter().enumerate() {
        if right > 0 && dist < points[right - 1].1 {
            left = right;
        }
        if dist - points[left].1 < target {
            continue;
        }
        while left < right && dist - points[left].1 >= target {
            let (t, d) = points[left];
            let (t1, d1) = points[left + 1];
            let (last_t, last_d) = points[right - 1];
            if d1 > d && d1 >= dist - target {
                best = best.min(time - t - (t1 - t) * (dist - target - d) / (d1 - d));
            }
            if dist > last_d && last_d <= d + target {
                best = best
                    .min(last_t - t + (time - last_t) * (d + target - last_d) / (dist - last_d));
            }
            if d1 > dist - target {
                break;
            }
            left += 1;
        }
    }
    best.is_finite().then_some(best)
}

// Find the maximum distance in a moving window of exactly 'seconds'.
// Between samples distance is piecewise linear, so a maximum occurs when
// either endpoint lands on a sample. Scan both sets of boundaries in O(n).
fn best_window(points: &[(f64, f64)], seconds: f64) -> f64 {
    let mut best = 0_f64;
    let mut left = 0;
    for (right, &(time, dist)) in points.iter().enumerate() {
        if right > 0 {
            let (last_t, last_d) = points[right - 1];
            let dt = time - last_t;
            if dt <= 0. || dt > 12. || dist < last_d || dist - last_d > 12. * dt {
                left = right;
                continue;
            }
        }
        while left < right && time - points[left].0 >= seconds {
            let (t, d) = points[left];
            let (t1, d1) = points[left + 1];
            let (prev_t, prev_d) = points[right - 1];
            // Window starting at the left sample.
            if t + seconds >= prev_t {
                let end = prev_d + (dist - prev_d) * (t + seconds - prev_t) / (time - prev_t);
                best = best.max(end - d);
            }
            // Window ending at the right sample.
            if t1 > time - seconds {
                let start = d + (d1 - d) * (time - seconds - t) / (t1 - t);
                best = best.max(dist - start);
                break;
            }
            left += 1;
        }
    }
    best
}

fn running_curve(points: &[(f64, f64)]) -> V {
    let mut result = json!({});
    for seconds in [
        30, 45, 60, 90, 120, 180, 240, 300, 480, 600, 720, 900, 1200, 1800, 2700, 3600, 5400, 7200,
        9000, 10800, 14400, 18000, 21600,
    ] {
        let meters = best_window(points, seconds as f64);
        if meters > 0. {
            result[seconds.to_string()] = json!(meters);
        }
    }
    result
}

// Integrate power over wall time. A measured zero counts, a missing value
// or a long recording gap starts a new continuous block.
fn power_curve(points: &[Point]) -> V {
    let mut result = json!({});
    let mut integral = vec![0.];
    let mut origin = 0.;
    let mut prev = None;
    for p in points {
        let Some(w) = p.power else {
            prev = None;
            continue;
        };
        if let Some((t, last)) = prev
            && p.sec - t <= 12.
            && p.sec > t
        {
            while origin + integral.len() as f64 <= p.sec {
                let area = integral.last().unwrap() + last;
                integral.push(area);
                let n = integral.len() - 1;
                for duration in [60, 300, 1200, 3600] {
                    if n >= duration {
                        let avg = (area - integral[n - duration]) / duration as f64;
                        let k = duration.to_string();
                        if avg > result[&k].as_f64().unwrap_or(-1.) {
                            result[&k] = json!(avg);
                        }
                    }
                }
            }
        } else {
            origin = p.sec;
            integral.truncate(1);
        }
        prev = Some((p.sec, w));
    }
    result
}

// Delta encoded coordinates, with breaks for long GPS gaps.
fn route(points: &[Point]) -> Vec<i32> {
    let mut path = vec![];
    let mut last = None;
    let mut x = 0;
    let mut y = 0;
    let spacing = (points.len() / 1800).max(1);
    for (i, p) in points.iter().enumerate() {
        if i % spacing != 0 && i + 1 != points.len() {
            continue;
        }
        let Some((lon, lat)) = p.position else {
            continue;
        };
        let u = (lon * 1e5).round() as i32;
        let v = (lat * 1e5).round() as i32;
        if let Some(t) = last {
            if p.sec - t > 90. || (u - x).abs() > 10000 || (v - y).abs() > 10000 {
                path.extend([0, 0]);
            } else if (u - x).abs() + (v - y).abs() < 18 {
                continue;
            }
        }
        path.extend([u - x, v - y]);
        x = u;
        y = v;
        last = Some(p.sec);
    }
    path
}
// Treat each sample as valid until the next sample, excluding recording gaps.
// Only include running speeds between 2:00 and 12:00 per kilometre.
fn efficiency(points: &[Point]) -> V {
    let mut bands = BTreeMap::<i32, (f64, f64, f64)>::new();
    for pair in points.windows(2) {
        let p = pair[0];
        let dt = pair[1].sec - p.sec;
        let (Some(s), Some(hr)) = (p.speed, p.hr) else {
            continue;
        };
        if !(dt > 0.
            && dt <= 12.
            && (120.0..720.).contains(&(1000. / s))
            && (30.0..=240.).contains(&hr))
        {
            continue;
        }
        let totals = bands.entry(hr as i32 / 5 * 5).or_default();
        totals.0 += dt;
        totals.1 += s * dt;
        totals.2 += hr * dt / 60.;
    }
    let mut result = json!({});
    for (low, (seconds, meters, beats)) in bands {
        if seconds >= 60. {
            result[low.to_string()] =
                json!({"speed":meters/seconds,"perBeat":meters/beats,"seconds":seconds});
        }
    }
    result
}
fn summarize(points: &[Point], run: bool, bike: bool, duration: f64) -> V {
    let mut overall = Stats::default();
    let mut bands: BTreeMap<String, Stats> = BTreeMap::new();
    let mut halves = [Mean::default(); 2];
    let mut distances = vec![];
    for p in points {
        overall.add(p);
        if (run || bike)
            && let Some(d) = p.distance
        {
            distances.push((p.sec, d));
        }
        if bike && let Some(w) = p.power.filter(|w| *w >= 25.) {
            bands
                .entry(format!("w{}", w as i32 / 25 * 25))
                .or_default()
                .add(p);
        }
        let Some(s) = p.speed else { continue };
        if run && (120.0..720.).contains(&(1000. / s)) {
            bands
                .entry(format!("p{}", (1000. / s) as i32 / 15 * 15))
                .or_default()
                .add(p);
            if let Some(hr) = p.hr {
                halves[usize::from(p.sec >= duration / 2.)].push(Some(hr / s));
            }
        }
        if bike && s >= 1. {
            bands
                .entry(format!("v{}", (s * 3.6) as i32 / 2 * 2))
                .or_default()
                .add(p);
        }
    }
    let mut out = overall.output(1);
    out["route"] = json!(route(points));
    out["bands"] = json!({});
    for (band, stats) in bands {
        let row = stats.output(30);
        if row.as_object().is_some_and(|o| !o.is_empty()) {
            out["bands"][&band] = row;
        }
    }
    if run {
        out["efficiency"] = efficiency(points);
        out["curve"] = running_curve(&distances);
        if halves.iter().all(|h| h.n >= 60) {
            out["drift"] =
                json!(100. * (halves[1].value().unwrap() / halves[0].value().unwrap() - 1.));
        }
    }
    if bike {
        let mut heights = points.iter().filter_map(|p| p.altitude);
        if let Some(mut bottom) = heights.next() {
            let mut peak = bottom;
            let mut ascent = 0.;
            for h in heights {
                if peak - bottom >= 2. && peak - h >= 2. {
                    ascent += peak - bottom;
                    bottom = h;
                    peak = h;
                }
                if h < bottom {
                    bottom = h;
                    peak = h;
                }
                peak = peak.max(h);
            }
            if peak - bottom >= 2. {
                ascent += peak - bottom;
            }
            out["ascent"] = json!(ascent);
        }
    }
    if run || bike {
        out["best"] = json!({});
        let targets: &[i32] = if run {
            &[1000, 5000, 10000, 21097, 42195]
        } else {
            &[5000, 10000, 20000, 40000]
        };
        for &m in targets {
            if let Some(s) = fastest(&distances, if m == 21097 { 21097.5 } else { m as f64 })
                && s > m as f64 / if run { 12. } else { 40. }
            {
                out["best"][m.to_string()] = json!(s);
            }
        }
    }
    if bike && overall.power.n > 1 {
        out["watts"] = power_curve(points);
    }
    out
}
async fn calculate(app: &App, id: &str, t: i64, duration: f64, sport: &str) -> Result<V> {
    let run = sport == "running" || sport.ends_with("_running") || sport == "run";
    let bike = sport.contains("cycl") || sport.contains("bik");
    let swim = sport.contains("swim");
    let cols = app.cols("activitygps");
    let index = |k| ix(cols, k).unwrap();
    let [hr, cad, fraction, speed, distance, power, lon, lat, extra] = [
        "heartrate",
        "cadence",
        "fractional_cadence",
        "speed",
        "distance",
        "power",
        "longitude",
        "latitude",
        "extra",
    ]
    .map(index);
    let altitude = index("altitude");
    let mut points = vec![];
    let stop = t + (duration.min(86400.) * 1e9) as i64 + 1_000_000;
    let mut from = t;
    while from < stop {
        let until = stop.min(from + 3600_000_000_000);
        for ((stamp, key), row) in latest(app.read("activitygps", from, until).await?, cols) {
            if key != id {
                continue;
            }
            let n = |i: usize| row[i].as_f64();
            let speed = n(speed).filter(|s| *s > 0. && *s < 60.);
            let cad = if run {
                row[extra]["DoubleCadence"]
                    .as_f64()
                    .or_else(|| Some(2. * (n(cad)? + n(fraction).unwrap_or_default())))
            } else if swim {
                row[extra]["SwimCadence"].as_f64().or_else(|| n(cad))
            } else {
                n(cad)
            }
            .filter(|c| *c > 0. && *c < 300.);
            let position = n(lon)
                .zip(n(lat))
                .filter(|(x, y)| x.abs() <= 180. && y.abs() < 85. && (*x != 0. || *y != 0.));
            points.push(Point {
                sec: (stamp - t) as f64 / 1e9,
                hr: n(hr).filter(|h| *h > 0. && *h <= 255.),
                cad,
                speed,
                distance: n(distance).filter(|d| *d >= 0.),
                power: n(power).filter(|p| *p >= 0. && *p < 4000.),
                stride: row[extra]["StrideLength"].as_f64().filter(|s| *s > 0.),
                altitude: n(altitude),
                position,
            });
        }
        from = until;
    }
    let mut out = summarize(&points, run, bike, duration);
    if swim {
        let cols = app.cols("activitylap");
        let mut laps = vec![];
        for ((stamp, key), row) in latest(app.read("activitylap", t, stop).await?, cols) {
            if key != id {
                continue;
            }
            let mut lap = row[ix(cols, "extra").unwrap()].clone();
            if !lap.is_object() {
                lap = json!({});
            }
            lap["t"] = json!(stamp / 1_000_000);
            for k in ["avg_hr", "distance", "elapsed_time"] {
                lap[k] = row[ix(cols, k).unwrap()].clone();
            }
            laps.push(lap);
        }
        out["laps"] = json!(laps);
    }
    Ok(out)
}

pub async fn api(
    State(app): State<App>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<V>, StatusCode> {
    let compact = q.contains_key("bests");
    let project = |v: &V| {
        if compact {
            json!({"best":v["best"],"curve":v["curve"]})
        } else {
            v.clone()
        }
    };
    let ids = q
        .get("ids")
        .ok_or(StatusCode::BAD_REQUEST)?
        .split(',')
        .collect::<std::collections::HashSet<_>>();
    if ids.len() > 20 || ids.contains("") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut out = json!({});
    let cols = app.cols("activitysummary");
    let rows = app
        .read(
            "activitysummary",
            0,
            Utc::now().timestamp_nanos_opt().unwrap(),
        )
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    for ((t, id), row) in latest(rows, cols).into_iter().rev() {
        if !ids.contains(id.as_str()) || !out[&id].is_null() {
            continue;
        }
        let duration = row[ix(cols, "elapsedduration").unwrap()]
            .as_f64()
            .unwrap_or_default();
        let sport = row[ix(cols, "activitytype").unwrap()]
            .as_str()
            .unwrap_or_default();
        if duration <= 0. {
            continue;
        }
        // Serialize cold reads so simultaneous dashboards cannot multiply memory use.
        let mut cache = app.performance.lock().await;
        if let Some(v) = cache.get(&id) {
            out[&id] = project(v);
            continue;
        }
        let v = calculate(&app, &id, t, duration, sport)
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        if cache.len() >= 2000 {
            cache.clear();
        }
        out[&id] = project(&v);
        cache.insert(id, v);
    }
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn efficiency_uses_time_and_omits_short_bands_and_gaps() {
        let mut points = (0..=10)
            .map(|i| Point {
                sec: i as f64 * 6.,
                hr: Some(150.),
                speed: Some(3.),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        points.push(Point {
            sec: 200.,
            hr: Some(140.),
            speed: Some(4.),
            ..Default::default()
        });
        let bands = efficiency(&points);
        assert_eq!(bands["150"]["seconds"], 60.);
        assert_eq!(bands["150"]["perBeat"], 1.2);
        points[1].hr = None;
        assert_eq!(efficiency(&points), json!({}));
    }
    #[test]
    fn exact_pace_windows_interpolate_either_endpoint() {
        let a = [(0., 0.), (7., 28.), (10., 31.), (18., 39.)];
        assert_eq!(best_window(&a, 8.), 29.);
        let b = [(0., 0.), (8., 8.), (11., 11.), (18., 39.)];
        assert_eq!(best_window(&b, 8.), 29.);
        assert_eq!(best_window(&b, 19.), 0.);
        assert_eq!(
            best_window(&[(0., 0.), (6., 12.), (20., 50.), (27., 64.)], 8.),
            0.
        );
        assert_eq!(
            best_window(&[(0., 0.), (6., 12.), (7., 0.), (13., 12.)], 8.),
            0.
        );
        assert_eq!(
            best_window(&[(0., 0.), (5., 10.), (10., 10.), (15., 20.)], 15.),
            20.
        );
        assert_eq!(
            best_window(&[(0., 0.), (5., 10.), (6., 900.), (12., 912.)], 8.),
            0.
        );
    }
    #[test]
    fn marathon_target_includes_full_distance() {
        let points = (0..=42195)
            .step_by(5)
            .map(|d| Point {
                sec: d as f64 / 4.,
                distance: Some(d as f64),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let run = summarize(&points, true, false, 10600.);
        assert_eq!(run["best"]["42195"], 42195. / 4.);
        assert_eq!(run["best"]["21097"], 21097.5 / 4.);
        assert_eq!(run["curve"]["30"], 120.);
    }
    #[test]
    fn distances_interpolate_both_edges() {
        let a = [(0., 0.), (10., 10.), (15., 25.), (45., 40.)];
        assert_eq!(fastest(&a, 20.), Some(10.));
        assert_eq!(fastest(&a, 50.), None);
        assert_eq!(fastest(&[(0., 0.), (2., 2.), (4., 0.), (5., 1.)], 3.), None);
    }
    #[test]
    fn gaps_are_not_zero_watts() {
        let mut points = (0..=60)
            .map(|i| Point {
                sec: i as f64,
                power: Some(if i < 30 { 200. } else { 0. }),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        assert_eq!(power_curve(&points)["60"], 100.);
        points[5].power = None;
        assert_eq!(power_curve(&points), json!({}));
    }
    #[test]
    fn matched_bands_require_paired_samples() {
        let p = Point {
            speed: Some(3.2),
            cad: Some(167.),
            ..Default::default()
        };
        assert!(summarize(&[p; 29], true, false, 30.)["bands"]["p300"].is_null());
        let v = summarize(&[p; 30], true, false, 30.);
        assert_eq!(v["bands"]["p300"]["cad"], 167.);
        assert!(v["bands"]["p300"]["hr"].is_null());
    }
}
