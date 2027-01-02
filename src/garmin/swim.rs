// Store length rows with their parent lap. Their timestamps are not guaranteed
// unique (or present), so the array order matters.
use super::*;
use fitparser::{FitDataRecord, profile::MesgNum};

fn stroke(out: &mut V, raw: &V) {
    if let Some(s) = raw.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 48
            && s.chars()
                .all(|c| c.is_ascii_alphabetic() || " _-".contains(c))
    }) {
        out["swimStroke"] = json!(s);
    }
}
pub(super) fn metrics(out: &mut V, src: &V) {
    copy(
        out,
        src,
        "averageSWOLF averageSwimCadence maxSwimCadence totalNumberOfStrokes averageStrokeDistance averageStrokes numberOfActiveLengths poolLength",
    );
    stroke(out, &src["swimStroke"]);
}
pub(super) fn lap(out: &mut V, src: &V) {
    metrics(out, src);
    let lengths: Vec<_> = list(&src["lengthDTOs"])
        .iter()
        .filter(|l| l.is_object())
        .map(|l| {
            let mut row = json!({});
            metrics(&mut row, l);
            copy(
                &mut row,
                l,
                "duration distance lengthIndex averageHR maxHR averageSpeed",
            );
            let t = ms(&l["startTimeGMT"]);
            if t > 0 {
                row["t"] = json!(t);
            }
            row
        })
        .collect();
    if !lengths.is_empty() {
        out["lengths"] = json!(lengths);
    }
    if src["duration"].is_number()
        && (out["lengths"].is_array()
            || out["swimStroke"].is_string()
            || out["averageSWOLF"].is_number())
    {
        out["swimDuration"] = src["duration"].clone();
    }
}

fn field(r: &FitDataRecord, name: &str) -> V {
    r.fields()
        .iter()
        .find(|f| f.name() == name)
        .map(|f| match f.value() {
            fitparser::Value::Timestamp(t) => json!(t.timestamp_millis()),
            v => json!(v),
        })
        .unwrap_or_default()
}
pub(super) struct Pool {
    lengths: Vec<V>,
}
impl Pool {
    pub(super) fn read(records: &[FitDataRecord]) -> Self {
        let pool = records
            .iter()
            .filter(|r| r.kind() == MesgNum::Session)
            .find_map(|r| field(r, "pool_length").as_f64().filter(|m| *m > 0.));
        let lengths=records.iter().filter(|r|r.kind()==MesgNum::Length).enumerate().map(|(i,r)| {
            let t=field(r,"start_time");
            let duration=field(r,"total_timer_time").as_f64().filter(|s|*s>0.).or_else(||field(r,"total_elapsed_time").as_f64());
            let mut row=json!({"t":t,"lengthIndex":field(r,"message_index").as_u64().unwrap_or(i as u64),"duration":duration});
            let strokes=field(r,"total_strokes");
            let kind=field(r,"length_type");
            if kind=="active" || kind==1 || (kind.is_null() && strokes.as_u64().is_some_and(|s|s>0)) {
                stroke(&mut row,&field(r,"swim_stroke"));
                row["totalNumberOfStrokes"]=strokes;
                row["distance"]=json!(pool);
                row["averageSpeed"]=field(r,"avg_speed");
                row["active"]=json!(true);
            } else if kind=="idle" || kind==0 {
                row["distance"]=json!(0);
            }
            row
        }).collect();
        Self { lengths }
    }
    pub(super) fn attach(&self, rec: &FitDataRecord, start: i64, lap: &mut V) {
        let mut extra = json!({});
        stroke(&mut extra, &field(rec, "swim_stroke"));
        if self.lengths.is_empty() && extra["swimStroke"].is_null() {
            return;
        }
        let first = field(rec, "first_length_index").as_u64();
        let count = field(rec, "num_lengths").as_u64();
        let end = start + (lap["elapsed_time"].as_f64().unwrap_or_default() * 1000.).round() as i64;
        let lengths: Vec<_> = self
            .lengths
            .iter()
            .filter(|l| {
                if let (Some(first), Some(count), Some(i)) =
                    (first, count, l["lengthIndex"].as_u64())
                {
                    return (first..first + count).contains(&i);
                }
                l["t"].as_i64().is_some_and(|t| (start..end).contains(&t))
            })
            .collect();
        if !lengths.is_empty() {
            extra["lengths"] = json!(lengths);
        }
        if !extra["lengths"].is_null() || !extra["swimStroke"].is_null() {
            extra["swimDuration"] = field(rec, "total_timer_time");
            lap["extra"] = extra;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_keep_active_and_rest_lengths_without_raw_metadata() {
        let mut out = json!({});
        lap(
            &mut out,
            &json!({"averageSWOLF":41,"swimStroke":"MIXED","lengthDTOs":[
            {"distance":25,"duration":26.4,"totalNumberOfStrokes":14,"swimStroke":"FREESTYLE","averageSWOLF":40,"startTimeGMT":"2026-01-02T00:00:00Z","other":999},
            {"duration":5},{"distance":25,"swimStroke":"BREASTSTROKE"}]}),
        );
        assert_eq!(out["averageSWOLF"], 41);
        assert_eq!(out["swimStroke"], "MIXED");
        let ls = list(&out["lengths"]);
        assert_eq!(ls.len(), 3);
        assert_eq!(ls[0]["t"], 1767312000000i64);
        assert_eq!(ls[0]["averageSWOLF"], 40);
        assert_eq!(ls[0]["totalNumberOfStrokes"], 14);
        assert!(
            ls[0]["other"].is_null()
                && ls[1]["swimStroke"].is_null()
                && ls[2]["averageSWOLF"].is_null()
        );
        let mut run = json!({});
        lap(&mut run, &json!({"duration":900,"lengthDTOs":null}));
        assert_eq!(run, json!({}));
    }
}

#[test]
fn lengths_survive_embedded_storage() {
    let path = std::env::temp_dir().join(format!(
        "garmin-swim-{}-{}",
        std::process::id(),
        Utc::now().timestamp_micros()
    ));
    std::fs::create_dir(&path).unwrap();
    let open = || breaktest_db::Database::open(&path, String::new(), false).unwrap();
    let schema: V = serde_json::from_str(include_str!("../../schema.json")).unwrap();
    let cols = list(&schema["tables"]["activitylap"]);
    let extra = ix(cols, "extra").unwrap();
    let mut row = vec![V::Null; cols.len()];
    row[0] = json!(1767312000000000000i64);
    row[extra] = json!({"lengths":[{"distance":25,"swimStroke":"BACKSTROKE","averageSWOLF":41}]});
    {
        let db = open();
        db.admin("/datasets/garmin/create", &schema).unwrap();
        db.admin(
            "/datasets/garmin/append",
            &json!({"table":"activitylap","rows":[row]}),
        )
        .unwrap();
        db.admin("/datasets/garmin/flush", &json!({})).unwrap();
    }
    let result=open().admin("/datasets/garmin/query",&json!({"table":"activitylap","start":1767312000000000000i64,"end":1767312001000000000i64})).unwrap();
    std::fs::remove_dir_all(path).unwrap();
    assert_eq!(result["rows"][0][extra], row[extra]);
}
