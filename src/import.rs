// Uploaded FIT activities use the same normalized laps and samples as sync.
// Guest files live separately and never enter the owner's database or AI tools.
use super::*;
use axum::{body::Bytes, http::HeaderMap};
use db::{Batch, ix, latest, put};
use fitparser::{FitDataRecord, profile::MesgNum};
const GUESTS: &str = "/data/guest-activities";

fn field(rec: &FitDataRecord, k: &str) -> V {
    rec.fields()
        .iter()
        .find(|f| f.name() == k)
        .map(|f| match f.value() {
            fitparser::Value::Timestamp(t) => json!(t.timestamp_millis()),
            v => json!(v),
        })
        .unwrap_or_default()
}

fn parse(data: &[u8], guest: bool) -> Result<(V, Batch)> {
    ensure!(
        data.get(8..12) == Some(b".FIT"),
        "Select an uncompressed activity .fit file."
    );
    let records = fitparser::from_bytes(data)
        .map_err(|_| anyhow::anyhow!("Could not decode this FIT file. Check its integrity."))?;
    let sessions: Vec<_> = records
        .iter()
        .filter(|r| r.kind() == MesgNum::Session)
        .collect();
    let first = *sessions
        .first()
        .context("No recorded activity session in this file.")?;
    let start = field(first, "start_time")
        .as_i64()
        .context("No session start time.")?;
    ensure!(
        start > 0 && start <= Utc::now().timestamp_millis() + 86400000,
        "Invalid activity date."
    );
    let mut end = start;
    let mut distance = 0.;
    let mut calories = 0.;
    let mut ascent = 0.;
    let mut has_ascent = false;
    for session in &sessions {
        let t = field(session, "start_time").as_i64().unwrap_or(start);
        let elapsed = field(session, "total_elapsed_time")
            .as_f64()
            .or_else(|| field(session, "total_timer_time").as_f64())
            .unwrap_or_default();
        end = end.max(t.saturating_add((elapsed * 1000.).round() as i64));
        distance += field(session, "total_distance")
            .as_f64()
            .unwrap_or_default();
        calories += field(session, "total_calories")
            .as_f64()
            .unwrap_or_default();
        if let Some(m) = field(session, "total_ascent").as_f64() {
            ascent += m;
            has_ascent = true;
        }
    }
    let duration = (end - start) as f64 / 1000.;
    ensure!(
        duration > 0. && duration <= 86400.,
        "A recorded session of up to 24 hours is required."
    );
    let sport = field(first, "sport");
    let sub = field(first, "sub_sport");
    let kind = if sessions.len() > 1 {
        "multi_sport"
    } else {
        match sport.as_str().unwrap_or("other") {
            "swimming"
                if sub == "lap_swimming"
                    || field(first, "pool_length").as_f64().is_some_and(|n| n > 0.) =>
            {
                "lap_swimming"
            }
            "swimming" if sub == "open_water" => "open_water_swimming",
            s if s.len() < 50 && s.chars().all(|c| c.is_ascii_alphabetic() || c == '_') => s,
            _ => "other",
        }
    };
    let hash = ring::digest::digest(&ring::digest::SHA256, data);
    let id = format!(
        "{}-{}",
        if guest { "guest" } else { "fit" },
        hash.as_ref()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let name = format!(
        "{} · {}",
        if guest { "Guest" } else { "FIT" },
        kind.replace('_', " ")
    );
    let tags = json!({"activityid":id,"activityname":kind});
    for record in &records {
        if matches!(
            record.kind(),
            MesgNum::Record | MesgNum::Lap | MesgNum::Length
        ) {
            let t = field(
                record,
                if record.kind() == MesgNum::Record {
                    "timestamp"
                } else {
                    "start_time"
                },
            );
            if let Some(t) = t.as_i64() {
                ensure!(
                    (start - 60000..=end + 60000).contains(&t),
                    "Record timestamp outside this session."
                );
            }
        }
    }
    let batch = garmin::personal::fit_points(&records, tags, start);
    ensure!(!batch.is_empty(), "No usable laps or track samples.");
    let mut summary = json!({"activityid":id,"activitytype":kind,"activityname":name,"distance":distance,"elapsedduration":duration,"calories":calories,"lapcount":batch.get("activitylap").map_or(0,|b|b.len()),"t":start});
    if has_ascent {
        summary["elevationgain"] = json!(ascent);
    }
    if sessions.len() == 1 {
        for (src, dst) in [
            ("avg_heart_rate", "averagehr"),
            ("max_heart_rate", "maxhr"),
            ("avg_speed", "averagespeed"),
            ("enhanced_avg_speed", "averagespeed"),
            ("total_timer_time", "movingduration"),
            ("max_speed", "maxspeed"),
        ] {
            let value = field(first, src);
            if value.is_number() {
                summary[dst] = value;
            }
        }
    }
    if summary["averagespeed"].is_null() {
        summary["averagespeed"] = json!(distance / duration);
    }
    if guest {
        summary["guest"] = json!(true);
    }
    Ok((summary, batch))
}

fn guest_track(batch: Batch) -> V {
    let mut track = json!({"activitygps":[],"activitylap":[]});
    for (name, rows) in batch {
        for ((t, _), mut row) in rows {
            row["t"] = json!(t / 1_000_000);
            if let Some(V::Object(extra)) = row.as_object_mut().unwrap().remove("extra") {
                row.as_object_mut().unwrap().extend(extra);
            }
            track[&name].as_array_mut().unwrap().push(row);
        }
    }
    track
}
pub fn guest(id: &str) -> Option<V> {
    if id.len() != 38
        || !id.starts_with("guest-")
        || !id[6..].chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    serde_json::from_slice(&fs::read(format!("{GUESTS}/{id}.json")).ok()?).ok()
}
pub fn guests() -> Vec<V> {
    fs::read_dir(GUESTS)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "summary"))
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path()).ok()?).ok())
        .collect()
}
pub async fn upload(
    State(app): State<App>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    data: Bytes,
) -> Result<Json<V>, StatusCode> {
    setup::same_origin(&headers)?;
    let guest = match q.get("owner").map(String::as_str) {
        Some("guest") => true,
        Some("me") => false,
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let _guard = app.importing.try_lock().map_err(|_| StatusCode::CONFLICT)?;
    let internal = StatusCode::INTERNAL_SERVER_ERROR;
    let (summary, mut batch) = match tokio::task::spawn_blocking(move || parse(&data, guest)).await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return Ok(Json(json!({"error":e.to_string()}))),
        Err(_) => return Err(StatusCode::UNPROCESSABLE_ENTITY),
    };
    let id = summary["activityid"].as_str().unwrap().to_owned();
    if guest {
        let duplicate = tokio::task::spawn_blocking(move || -> Result<bool> {
            fs::create_dir_all(GUESTS)?;
            let base = format!("{GUESTS}/{}", summary["activityid"].as_str().unwrap());
            if std::path::Path::new(&format!("{base}.summary")).exists() {
                return Ok(true);
            }
            for (ext, value) in [("json", guest_track(batch)), ("summary", summary)] {
                fs::write(format!("{base}.tmp"), serde_json::to_vec(&value)?)?;
                fs::rename(format!("{base}.tmp"), format!("{base}.{ext}"))?;
            }
            Ok(false)
        })
        .await
        .map_err(|_| internal)?
        .map_err(|_| internal)?;
        return Ok(Json(json!({"id":id,"duplicate":duplicate})));
    }
    let t = summary["t"].as_i64().unwrap();
    let rows = app
        .read(
            "activitysummary",
            (t - 1000) * 1_000_000,
            (t + 1001) * 1_000_000,
        )
        .await
        .map_err(|_| internal)?;
    let cols = app.cols("activitysummary");
    for ((_, existing), row) in latest(rows, cols) {
        if existing == id
            || (row[ix(cols, "elapsedduration").unwrap()]
                .as_f64()
                .is_some_and(|d| d > 0.)
                && !existing.is_empty())
        {
            return Ok(Json(json!({"id":existing,"duplicate":true})));
        }
    }
    put(&mut batch, "activitysummary", t, summary);
    app.save(batch, "FIT import").await.map_err(|_| internal)?;
    Ok(Json(json!({"id":id,"duplicate":false})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_invalid_input() {
        assert!(parse(b"not a fit file", true).is_err());
        assert!(guest("guest-../file").is_none());
    }
    #[test]
    fn imports_one_running_session_under_separate_owners() {
        // Minimal FIT session and heart rate sample.
        let mut bytes = vec![
            0x40, 0, 0, 18, 0, 4, 2, 4, 0x86, 5, 1, 0, 7, 4, 0x86, 9, 4, 0x86, 0,
        ];
        bytes.extend(1_000_000_000u32.to_le_bytes());
        bytes.push(1);
        bytes.extend(60_000u32.to_le_bytes());
        bytes.extend(20_000u32.to_le_bytes());
        bytes.extend([0x41, 0, 0, 20, 0, 2, 253, 4, 0x86, 3, 1, 2, 1]);
        bytes.extend(1_000_000_001u32.to_le_bytes());
        bytes.push(145);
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
        let (own, _) = parse(&file, false).unwrap();
        let (other, b) = parse(&file, true).unwrap();
        assert_eq!(own["activitytype"], "running");
        assert_eq!(own["distance"], 200.);
        assert_eq!(own["elapsedduration"], 60.);
        assert_ne!(other["activityid"], own["activityid"]);
        assert_eq!(
            other["activityid"],
            parse(&file, true).unwrap().0["activityid"]
        );
        assert_eq!(
            guest_track(b)["activitygps"][0]["heartrate"].as_f64(),
            Some(145.)
        );
    }
}
