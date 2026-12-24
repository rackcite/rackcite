//! Periodic fixing snapshots with a SHA-256 hash chain, persisted atomically
//! to a JSON file in the data volume. History starts when recording starts —
//! no historical fixings are ever backfilled or invented.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::receipts::new_receipt_id;
use crate::x402::rfc3339_from_unix;

pub const GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
pub const MAX_FIXING_ENTRIES: usize = 500;
pub const DEFAULT_FIXING_INTERVAL_SECS: u64 = 3600;
pub const MIN_FIXING_INTERVAL_SECS: u64 = 60;

/// Top variants used for live ticker and periodic fixings.
pub const TOP_VARIANTS: &[(&str, &str)] = &[
    ("H100", "SXM"),
    ("H200", "SXM"),
    ("B200", "SXM"),
    ("A100", "PCIe-80GB"),
    ("RTX4090", "standard"),
    ("RTX5090", "standard"),
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FixingRow {
    pub gpu: String,
    pub variant: String,
    pub provider: String,
    pub price_per_hour_usd: f64,
    pub total_168h: f64,
    pub checked_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FixingEntry {
    pub id: String,
    pub recorded_at: String,
    pub rows: Vec<FixingRow>,
    pub prev_hash: String,
    pub hash: String,
}

pub fn canonical_rows(rows: &[FixingRow]) -> String {
    let mut sorted = rows.to_vec();
    sorted.sort_by(|a, b| {
        a.gpu
            .cmp(&b.gpu)
            .then_with(|| a.variant.cmp(&b.variant))
            .then_with(|| a.provider.cmp(&b.provider))
    });
    sorted
        .iter()
        .map(|r| {
            let clean_provider: String = r
                .provider
                .chars()
                .map(|c| if c == '|' || c == ';' { ' ' } else { c })
                .collect();
            let price_cents = (r.price_per_hour_usd * 100.0).round() as i64;
            let total_cents = (r.total_168h * 100.0).round() as i64;
            format!(
                "{}|{}|{}|{}|{}|{}",
                r.gpu, r.variant, clean_provider, price_cents, total_cents, r.checked_at
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

pub fn compute_hash(prev_hash: &str, rows: &[FixingRow], recorded_at: &str) -> String {
    let input = format!("{prev_hash}{}{recorded_at}", canonical_rows(rows));
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn is_64_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn verify_chain(entries: &[FixingEntry]) -> bool {
    for (i, entry) in entries.iter().enumerate() {
        if !is_64_hex(&entry.hash) || !is_64_hex(&entry.prev_hash) {
            return false;
        }
        if compute_hash(&entry.prev_hash, &entry.rows, &entry.recorded_at) != entry.hash {
            return false;
        }
        if i > 0 && entry.prev_hash != entries[i - 1].hash {
            return false;
        }
    }
    true
}

pub fn should_append(entries: &[FixingEntry], now_unix: i64, interval_secs: u64) -> bool {
    match entries.last() {
        None => true,
        Some(last) => match rfc3339_to_unix(&last.recorded_at) {
            Some(ts) => now_unix - ts >= interval_secs as i64,
            None => true,
        },
    }
}

pub fn append_fixing_entry(
    entries: &mut Vec<FixingEntry>,
    rows: Vec<FixingRow>,
    recorded_at: String,
) -> Result<FixingEntry, String> {
    let prev_hash = entries
        .last()
        .map(|e| e.hash.clone())
        .unwrap_or_else(|| GENESIS_PREV_HASH.to_string());
    let hash = compute_hash(&prev_hash, &rows, &recorded_at);
    let entry = FixingEntry {
        id: new_receipt_id()?,
        recorded_at,
        rows,
        prev_hash,
        hash,
    };
    entries.push(entry.clone());
    if entries.len() > MAX_FIXING_ENTRIES {
        let excess = entries.len() - MAX_FIXING_ENTRIES;
        entries.drain(..excess);
    }
    Ok(entry)
}

/// Parse `YYYY-MM-DDTHH:MM:SSZ` (RFC3339 UTC second precision) to Unix seconds.
pub fn rfc3339_to_unix(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> { s.get(a..z)?.parse().ok() };
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hh, mm, ss) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = (if y_adj >= 0 { y_adj } else { y_adj - 399 }) / 400;
    let yoe = y_adj - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

pub fn fixing_interval_secs_from_env() -> u64 {
    std::env::var("FIXING_INTERVAL_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_FIXING_INTERVAL_SECS)
        .max(MIN_FIXING_INTERVAL_SECS)
}

#[derive(Clone)]
pub struct FixingStore {
    path: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
}

impl FixingStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Arc::new(path.into()),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn from_env() -> Self {
        let path = std::env::var("FIXING_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "data/fixing.json".to_string());
        Self::new(path)
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    async fn read_all(&self) -> Result<Vec<FixingEntry>, String> {
        match tokio::fs::read_to_string(self.path()).await {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Ok(Vec::new());
                }
                serde_json::from_str::<Vec<FixingEntry>>(&raw)
                    .map_err(|e| format!("fixing file {} invalid: {e}", self.path().display()))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(format!("failed to read {}: {err}", self.path().display())),
        }
    }

    pub async fn list(&self) -> Result<Vec<FixingEntry>, String> {
        let _guard = self.lock.lock().await;
        self.read_all().await
    }

    /// Append a snapshot only if the latest recorded entry is at least
    /// `interval_secs` old (or history is empty). An empty quote set is skipped
    /// without blocking a later non-empty snapshot from starting history.
    pub async fn record_if_due(
        &self,
        rows: Vec<FixingRow>,
        now: i64,
        interval_secs: u64,
    ) -> Result<Option<FixingEntry>, String> {
        let _guard = self.lock.lock().await;
        let mut entries = self.read_all().await?;
        if rows.is_empty() {
            // Never persist an empty snapshot that pretends to be a fixing.
            return Ok(None);
        }
        if !should_append(&entries, now, interval_secs) {
            return Ok(None);
        }
        let entry = append_fixing_entry(&mut entries, rows, rfc3339_from_unix(now))?;
        self.write_all(&entries).await?;
        Ok(Some(entry))
    }

    pub async fn write_all(&self, entries: &[FixingEntry]) -> Result<(), String> {
        if let Some(dir) = self.path().parent() {
            if !dir.as_os_str().is_empty() {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| format!("failed to create fixing dir: {e}"))?;
            }
        }
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = PathBuf::from(format!(
            "{}.{}.{}.{}.tmp",
            self.path().to_string_lossy(),
            std::process::id(),
            nanos,
            seq
        ));
        let mut bytes = serde_json::to_vec_pretty(entries)
            .map_err(|e| format!("failed to serialize fixings: {e}"))?;
        bytes.push(b'\n');
        let write_result = async {
            use tokio::io::AsyncWriteExt;
            let mut opts = tokio::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                opts.mode(0o600);
            }
            let mut file = opts
                .open(&tmp)
                .await
                .map_err(|e| format!("failed to create temp fixing file: {e}"))?;
            file.write_all(&bytes)
                .await
                .map_err(|e| format!("failed to write temp fixing file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("failed to sync temp fixing file: {e}"))?;
            Ok::<(), String>(())
        }
        .await;
        if let Err(err) = write_result {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err);
        }
        if let Err(err) = tokio::fs::rename(&tmp, self.path()).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(format!("failed to atomically replace fixing file: {err}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rows(price: f64) -> Vec<FixingRow> {
        vec![
            FixingRow {
                gpu: "H100".into(),
                variant: "SXM".into(),
                provider: "RunPod Secure".into(),
                price_per_hour_usd: price,
                total_168h: price * 168.0,
                checked_at: "2026-12-24T12:00:00Z".into(),
            },
            FixingRow {
                gpu: "A100".into(),
                variant: "PCIe-80GB".into(),
                provider: "Lambda".into(),
                price_per_hour_usd: 1.99,
                total_168h: 1.99 * 168.0,
                checked_at: "2026-12-24T12:00:00Z".into(),
            },
        ]
    }

    #[test]
    fn rfc3339_roundtrip_matches_x402_formatter() {
        for ts in [0, 1_700_000_000, 1_796_000_000, 2_000_000_000, 951_782_400] {
            let formatted = rfc3339_from_unix(ts);
            assert_eq!(rfc3339_to_unix(&formatted), Some(ts), "ts={ts} {formatted}");
        }
        assert!(rfc3339_to_unix("garbage").is_none());
        assert!(rfc3339_to_unix("2026-99-99T99:99:99Z").is_none());
    }

    #[test]
    fn hash_chain_verifies_and_detects_tamper() {
        let mut chain = Vec::new();
        assert!(should_append(&chain, 1000, 3600));
        let e1 = append_fixing_entry(&mut chain, sample_rows(2.50), "2026-12-24T10:00:00Z".into()).unwrap();
        assert_eq!(e1.prev_hash, GENESIS_PREV_HASH);
        assert!(verify_chain(&chain));

        // Dedupe within interval, append after interval.
        assert!(should_append(&chain, 1_800_000_000, 3600));
        let t1 = rfc3339_to_unix(&e1.recorded_at).unwrap();
        assert!(!should_append(&chain, t1 + 3599, 3600));
        assert!(should_append(&chain, t1 + 3600, 3600));

        let e2 = append_fixing_entry(&mut chain, sample_rows(2.40), "2026-12-24T11:00:00Z".into()).unwrap();
        assert_eq!(e2.prev_hash, e1.hash);
        assert!(verify_chain(&chain));

        // Tamper row price.
        let mut tampered = chain.clone();
        tampered[1].rows[0].price_per_hour_usd = 0.01;
        assert!(!verify_chain(&tampered));
        // Tamper prevHash linkage.
        let mut tampered2 = chain.clone();
        tampered2[1].prev_hash = GENESIS_PREV_HASH.to_string();
        assert!(!verify_chain(&tampered2));
        // Tamper recordedAt.
        let mut tampered3 = chain.clone();
        tampered3[0].recorded_at = "2026-12-24T10:00:01Z".into();
        assert!(!verify_chain(&tampered3));

        // Order independence of canonical rows.
        let mut reversed = sample_rows(2.50);
        reversed.reverse();
        assert_eq!(canonical_rows(&reversed), canonical_rows(&sample_rows(2.50)));

        // Cap at MAX_FIXING_ENTRIES while preserving internal chain validity.
        let mut capped = chain.clone();
        for i in 0..(MAX_FIXING_ENTRIES + 5) {
            append_fixing_entry(&mut capped, sample_rows(2.0 + i as f64 * 0.01), rfc3339_from_unix(1_800_000_000 + i as i64 * 3600)).unwrap();
        }
        assert_eq!(capped.len(), MAX_FIXING_ENTRIES);
        assert!(verify_chain(&capped));
    }

    #[tokio::test]
    async fn store_dedupes_by_interval_and_persists_atomically() {
        let dir = std::env::temp_dir().join(format!("rackcite-fix-test-{}-{}", std::process::id(), now_unix_nanos()));
        let path = dir.join("fixing.json");
        let store = FixingStore::new(&path);
        let now = rfc3339_to_unix("2026-12-24T12:00:00Z").unwrap();
        let first = store.record_if_due(sample_rows(2.5), now, 3600).await.unwrap();
        assert!(first.is_some());
        // Too soon -> no duplicate.
        assert!(store.record_if_due(sample_rows(2.4), now + 60, 3600).await.unwrap().is_none());
        // After interval -> appended.
        assert!(store.record_if_due(sample_rows(2.3), now + 3600, 3600).await.unwrap().is_some());
        // Empty rows never written as a fixing.
        assert!(store.record_if_due(Vec::new(), now + 7200, 3600).await.unwrap().is_none());
        let entries = FixingStore::new(&path).list().await.unwrap();
        assert_eq!(entries.len(), 2);
        assert!(verify_chain(&entries));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn now_unix_nanos() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn empty_startup_snapshot_does_not_block_history_starting_later() {
        let dir = std::env::temp_dir().join(format!(
            "rackcite-fix-empty-start-{}-{}",
            std::process::id(),
            now_unix_nanos()
        ));
        let path = dir.join("fixing.json");
        let store = FixingStore::new(&path);
        let now = rfc3339_to_unix("2026-12-24T12:00:00Z").unwrap();
        // Startup sees no quotes yet: nothing written, no phantom entry.
        assert!(store.record_if_due(Vec::new(), now, 3600).await.unwrap().is_none());
        assert!(store.list().await.unwrap().is_empty());
        // Later quotes arrive: history must still be able to start.
        let first = store.record_if_due(sample_rows(2.5), now + 60, 3600).await.unwrap();
        assert!(first.is_some());
        let entries = store.list().await.unwrap();
        assert_eq!(entries.len(), 1);
        assert!(verify_chain(&entries));
        // Once history exists, the interval still applies.
        assert!(store.record_if_due(sample_rows(2.4), now + 120, 3600).await.unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

}
