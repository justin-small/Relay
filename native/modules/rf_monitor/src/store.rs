//! What the RF monitor keeps on disk: venue baselines (a sweep per room) and IQ clips around dropouts. Both live under the
//! module's own folder in Relay's state directory. A browser only ever names one by its id, never a file name: an id is
//! checked (`settings::good_id`) before it is joined to a path.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::settings::good_id;

/// Baselines kept at most. A baseline is a sweep binned to `BASELINE_STEP_HZ`, so it is small.
pub const MOST_BASELINES: usize = 20;
/// Clips kept at most, and the most they may use together.
pub const MOST_CLIPS: usize = 20;
pub const CLIP_BYTES: u64 = 128 * 1024 * 1024;
/// Sweeps are stored and drawn in bins of this width.
pub const BASELINE_STEP_HZ: f64 = 25_000.0;

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

fn io(e: &std::io::Error) -> &'static str {
    tracing::warn!("rf_monitor storage: {e}");
    "The RF monitor's folder could not be written."
}

/// An id from the clock, such as `b1ab2c3d4e`: unique enough for what one operator saves.
pub fn new_id(prefix: &str, now_ms: u128) -> String {
    let mut n = now_ms;
    let mut digits = String::new();
    while n > 0 {
        digits.insert(0, char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }
    format!("{prefix}{digits}")
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn folder(&self, kind: &str) -> PathBuf {
        self.root.join(kind)
    }

    fn file(&self, kind: &str, id: &str, ext: &str) -> Option<PathBuf> {
        good_id(id).then(|| self.folder(kind).join(format!("{id}.{ext}")))
    }

    async fn ensure(&self, kind: &str) -> Result<PathBuf, &'static str> {
        let dir = self.folder(kind);
        tokio::fs::create_dir_all(&dir).await.map_err(|e| io(&e))?;
        Ok(dir)
    }

    /// Every `*.json` in a kind's folder, newest first by the `at` in each.
    async fn all(&self, kind: &str) -> Vec<Value> {
        let mut out = Vec::new();
        let Ok(mut dir) = tokio::fs::read_dir(self.folder(kind)).await else { return out };
        while let Ok(Some(entry)) = dir.next_entry().await {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Some(v) = tokio::fs::read(&path).await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                out.push(v);
            }
        }
        out.sort_by_key(|v| std::cmp::Reverse(v["at"].as_u64().unwrap_or(0)));
        out
    }

    // --- baselines -------------------------------------------------------------------------------------------------

    /// Save a sweep as a baseline. `points` are `(Hz, dBFS)`, already binned.
    pub async fn save_baseline(&self, id: &str, name: &str, at: u64, points: &[(f64, f32)]) -> Result<(), &'static str> {
        let path = self.file("baselines", id, "json").ok_or("That is not a baseline id.")?;
        if self.baselines().await.len() >= MOST_BASELINES && !path.exists() {
            return Err("Relay keeps at most 20 baselines. Delete one first.");
        }
        self.ensure("baselines").await?;
        let rows: Vec<Value> = points.iter().map(|(hz, v)| json!([(hz / 1e3).round() / 1e3, (f64::from(*v) * 10.0).round() / 10.0])).collect();
        let body = json!({"id": id, "name": name, "at": at, "points": rows});
        tokio::fs::write(&path, body.to_string()).await.map_err(|e| io(&e))
    }

    /// Every baseline without its points.
    pub async fn baselines(&self) -> Vec<Value> {
        self.all("baselines")
            .await
            .into_iter()
            .map(|b| {
                let (first, last) = (b["points"].as_array().and_then(|p| p.first()), b["points"].as_array().and_then(|p| p.last()));
                json!({"id": b["id"], "name": b["name"], "at": b["at"], "start_mhz": first.map(|p| p[0].clone()), "stop_mhz": last.map(|p| p[0].clone())})
            })
            .collect()
    }

    /// A baseline's points as `(Hz, dBFS)`.
    pub async fn baseline(&self, id: &str) -> Option<(String, Vec<(f64, f32)>)> {
        let path = self.file("baselines", id, "json")?;
        let v: Value = serde_json::from_slice(&tokio::fs::read(path).await.ok()?).ok()?;
        let points = v["points"].as_array()?.iter().filter_map(|p| Some((p[0].as_f64()? * 1e6, p[1].as_f64()? as f32))).collect();
        Some((v["name"].as_str().unwrap_or("").to_owned(), points))
    }

    pub async fn delete_baseline(&self, id: &str) -> bool {
        match self.file("baselines", id, "json") {
            Some(path) => tokio::fs::remove_file(path).await.is_ok(),
            None => false,
        }
    }

    // --- clips -----------------------------------------------------------------------------------------------------

    /// Keep a clip of raw 8-bit IQ with its description, then drop the oldest clips past the limits.
    pub async fn save_clip(&self, id: &str, meta: &Value, iq: &[u8]) -> Result<(), &'static str> {
        let (data, info) = (self.file("clips", id, "cu8"), self.file("clips", id, "json"));
        let (Some(data), Some(info)) = (data, info) else { return Err("That is not a clip id.") };
        self.ensure("clips").await?;
        tokio::fs::write(&data, iq).await.map_err(|e| io(&e))?;
        tokio::fs::write(&info, meta.to_string()).await.map_err(|e| io(&e))?;
        self.trim_clips().await;
        Ok(())
    }

    pub async fn clips(&self) -> Vec<Value> {
        self.all("clips").await
    }

    /// Oldest clips go first until at most `MOST_CLIPS` remain and they fit `CLIP_BYTES`.
    async fn trim_clips(&self) {
        let mut clips = self.clips().await; // newest first
        let mut total: u64 = 0;
        let mut keep = 0;
        for clip in &clips {
            total += clip["bytes"].as_u64().unwrap_or(0);
            if keep >= MOST_CLIPS || total > CLIP_BYTES {
                break;
            }
            keep += 1;
        }
        for clip in clips.drain(keep.max(1)..) {
            if let Some(id) = clip["id"].as_str() {
                self.delete_clip(id).await;
            }
        }
    }

    pub async fn delete_clip(&self, id: &str) -> bool {
        let (Some(data), Some(info)) = (self.file("clips", id, "cu8"), self.file("clips", id, "json")) else { return false };
        let gone = tokio::fs::remove_file(&info).await.is_ok();
        let _ = tokio::fs::remove_file(&data).await;
        gone
    }

    /// The path of a clip's raw samples, for a download.
    pub fn clip_path(&self, id: &str) -> Option<PathBuf> {
        self.file("clips", id, "cu8")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        std::env::temp_dir().join(format!("relay-rf-store-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
    }

    #[test]
    fn ids_come_from_the_clock_and_are_path_safe() {
        let id = new_id("b", 1_765_000_000_000);
        assert!(good_id(&id), "{id}");
        assert_ne!(id, new_id("b", 1_765_000_000_001));
        assert_eq!(new_id("c", 0), "c");
    }

    #[tokio::test]
    async fn a_baseline_round_trips_and_a_path_is_never_an_id() {
        let store = Store::new(temp());
        let points = vec![(500e6 + 12_500.0, -60.0), (500e6 + 37_500.0, -22.5)];
        store.save_baseline("b1", "Main room", 100, &points).await.expect("saved");
        let listed = store.baselines().await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "Main room");
        let (name, back) = store.baseline("b1").await.expect("read back");
        assert_eq!(name, "Main room");
        assert_eq!(back.len(), 2);
        // frequencies are kept to the kHz: a sweep's bins are 25 kHz wide
        assert!((back[1].0 - 500_037_500.0).abs() <= 500.0 && (back[1].1 + 22.5).abs() < 0.01);
        assert!(store.save_baseline("../evil", "x", 1, &points).await.is_err());
        assert!(store.baseline("../b1").await.is_none());
        assert!(!store.delete_baseline("../b1").await);
        assert!(store.delete_baseline("b1").await);
        assert!(store.baselines().await.is_empty());
        let _ = tokio::fs::remove_dir_all(store.root()).await;
    }

    #[tokio::test]
    async fn baselines_are_limited_but_one_can_be_replaced() {
        let store = Store::new(temp());
        for n in 0..MOST_BASELINES {
            store.save_baseline(&format!("b{n}"), "r", n as u64, &[(1e6, -50.0)]).await.expect("saved");
        }
        assert!(store.save_baseline("extra", "r", 99, &[(1e6, -50.0)]).await.is_err());
        assert!(store.save_baseline("b3", "again", 99, &[(1e6, -40.0)]).await.is_ok());
        let _ = tokio::fs::remove_dir_all(store.root()).await;
    }

    #[tokio::test]
    async fn the_oldest_clips_go_first_when_there_are_too_many() {
        let store = Store::new(temp());
        for n in 0..(MOST_CLIPS + 3) {
            let id = format!("c{n}");
            store.save_clip(&id, &json!({"id": id, "at": n, "bytes": 4}), &[1, 2, 3, 4]).await.expect("saved");
        }
        let kept = store.clips().await;
        assert_eq!(kept.len(), MOST_CLIPS);
        assert_eq!(kept[0]["id"], format!("c{}", MOST_CLIPS + 2), "newest first");
        assert!(store.clip_path("c0").is_some_and(|p| !p.exists()), "the oldest data is gone too");
        assert!(store.clip_path("../c1").is_none());
        let _ = tokio::fs::remove_dir_all(store.root()).await;
    }

    #[tokio::test]
    async fn clips_are_trimmed_to_the_size_limit_but_the_newest_always_stays() {
        let store = Store::new(temp());
        for n in 0..3u64 {
            let id = format!("c{n}");
            store.save_clip(&id, &json!({"id": id, "at": n, "bytes": CLIP_BYTES / 2 + 1}), &[0]).await.expect("saved");
        }
        let kept: Vec<Value> = store.clips().await;
        assert_eq!(kept.iter().map(|c| c["id"].clone()).collect::<Vec<_>>(), vec![json!("c2")]);
        let _ = tokio::fs::remove_dir_all(store.root()).await;
    }
}
