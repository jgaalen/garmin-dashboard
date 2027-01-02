use super::*;
use std::collections::BTreeMap;
pub type Row = Vec<V>;
pub type Batch = BTreeMap<String, BTreeMap<(i64, String), V>>;
pub fn ms(v: &V) -> i64 {
    if let Some(t) = v.as_i64() {
        return t;
    }
    if let Some(t) = v.as_f64() {
        return t.round() as i64;
    }
    let Some(s) = v.as_str() else { return 0 };
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.timestamp_millis())
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(&s.replace(' ', "T"), "%Y-%m-%dT%H:%M:%S%.f")
                .map(|d| d.and_utc().timestamp_millis())
        })
        .unwrap_or(0)
}
pub fn put(batch: &mut Batch, name: &str, t: i64, fields: V) {
    if t <= 0 {
        return;
    }
    let key = (
        t * 1_000_000,
        fields["activityid"]
            .as_str()
            .or_else(|| fields["measurement"].as_str())
            .unwrap_or("")
            .to_owned(),
    );
    let entry = batch
        .entry(name.into())
        .or_default()
        .entry(key)
        .or_insert(json!({}));
    if let Some(map) = fields.as_object() {
        for (k, v) in map {
            if !v.is_null() {
                entry[k.to_lowercase()] = v.clone()
            }
        }
    }
}
pub fn ix(cols: &[V], key: &str) -> Option<usize> {
    cols.iter().position(|c| c[0] == key)
}
pub fn latest(rows: Vec<Row>, cols: &[V]) -> BTreeMap<(i64, String), Row> {
    let id = ix(cols, "activityid").or_else(|| ix(cols, "measurement"));
    let mut out = BTreeMap::new();
    for r in rows {
        let k = (
            r[0].as_i64().unwrap(),
            id.and_then(|i| r[i].as_str()).unwrap_or("").to_string(),
        );
        let rev = |r: &Row| r.last().and_then(V::as_i64).unwrap_or_default();
        if out.get(&k).is_none_or(|old| rev(old) <= rev(&r)) {
            out.insert(k, r);
        }
    }
    out
}
impl App {
    pub fn cols(&self, name: &str) -> &[V] {
        self.schema["tables"][name].as_array().unwrap()
    }
    pub async fn post(&self, path: &str, data: V) -> Result<V> {
        let db = self.db.clone();
        let route = format!("/datasets/garmin/{path}");
        tokio::task::spawn_blocking(move || db.admin(&route, &data))
            .await?
            .map_err(anyhow::Error::msg)
    }
    pub async fn read(&self, name: &str, from: i64, to: i64) -> Result<Vec<Row>> {
        let mut v = self
            .post("query", json!({"table":name,"start":from,"end":to}))
            .await?;
        Ok(serde_json::from_value(v["rows"].take())?)
    }
    pub async fn save(&self, batch: Batch, device: &str) -> Result<usize> {
        let mut n = 0;
        for (name, points) in batch {
            let cols = self.cols(&name);
            let start = points.first_key_value().unwrap().0.0;
            let end = points.last_key_value().unwrap().0.0;
            let mut old = latest(self.read(&name, start, end + 1).await?, cols);
            let mut rows = vec![];
            for (key, mut fields) in points {
                let mut row = old
                    .remove(&key)
                    .unwrap_or_else(|| vec![V::Null; cols.len()]);
                let prev = row.clone();
                row[0] = json!(key.0);
                fields["device"] = json!(device);
                fields["database_name"] = json!("GarminStats");
                for (i, c) in cols.iter().enumerate().skip(1) {
                    let k = c[0].as_str().unwrap();
                    let v = &fields[k];
                    if v.is_null() || (k == "device" && device == "Garmin" && !prev[i].is_null()) {
                        continue;
                    }
                    row[i] = match c[1].as_str().unwrap() {
                        "float64" => json!(v.as_f64()),
                        "int64" => {
                            json!(v.as_i64().or_else(|| v.as_f64().map(|x| x.round() as i64)))
                        }
                        "text" if !v.is_string() => json!(v.to_string()),
                        // A refresh may omit optional swim fields supplied by
                        // an earlier sync. Preserve those on the same lap.
                        "json"
                            if name == "activitylap"
                                && k == "extra"
                                && prev[i].is_object()
                                && v.is_object() =>
                        {
                            let mut merged = prev[i].clone();
                            for (key, value) in v.as_object().unwrap() {
                                if !value.is_null() {
                                    merged[key] = value.clone();
                                }
                            }
                            merged
                        }
                        _ => v.clone(),
                    };
                }
                if row != prev {
                    *row.last_mut().unwrap() = json!(Utc::now().timestamp_micros());
                    rows.push(row)
                }
            }
            let invalidate = matches!(
                name.as_str(),
                "activitygps" | "activitylap" | "activitysummary"
            ) && !rows.is_empty();
            for chunk in rows.chunks(3000) {
                self.post("append", json!({"table":name,"rows":chunk}))
                    .await?;
                n += chunk.len()
            }
            if invalidate && let Some(i) = ix(cols, "activityid") {
                let mut cache = self.performance.lock().await;
                for id in rows.iter().filter_map(|row| row[i].as_str()) {
                    cache.remove(id);
                }
            }
        }
        if n > 0 {
            self.post("flush", json!({})).await?;
        }
        Ok(n)
    }
}
