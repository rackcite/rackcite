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

/// Top variants used for the live ticker (homepage/console/dashboard).
/// Fixing snapshots use the full catalog via `fixing_scope_pairs()`.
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
    /// Additive metadata for entries recorded with full-catalog scope.
    /// Legacy entries (before the full-catalog release) omit this field and
    /// covered only TOP_VARIANTS; omitting it keeps old entries byte-compatible
    /// and does not change canonical_rows/compute_hash semantics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_catalog_variants: Option<usize>,
}

/// Full-catalog fixing scope: every catalog variant, in CATALOG order.
/// Variants with no comparable quote at fixing time are simply absent from
/// that entry (never invented, never carried forward silently).
pub fn fixing_scope_pairs() -> Vec<(String, String)> {
    crate::catalog::CATALOG
        .iter()
        .map(|v| (v.gpu.to_string(), v.variant.to_string()))
        .collect()
}

/// Distinct (gpu, variant) pairs present in an entry.
pub fn entry_variant_count(entry: &FixingEntry) -> usize {
    let mut pairs: Vec<(&str, &str)> = entry
        .rows
        .iter()
        .map(|r| (r.gpu.as_str(), r.variant.as_str()))
        .collect();
    pairs.sort_unstable();
    pairs.dedup();
    pairs.len()
}

/// Catalog variants absent from an entry (no comparable quote at fixing time).
pub fn entry_absent_variant_count(entry: &FixingEntry) -> usize {
    let mut present: Vec<(&str, &str)> = entry
        .rows
        .iter()
        .map(|r| (r.gpu.as_str(), r.variant.as_str()))
        .collect();
    present.sort_unstable();
    present.dedup();
    crate::catalog::CATALOG
        .iter()
        .filter(|v| !present.iter().any(|(g, va)| *g == v.gpu && *va == v.variant))
        .count()
}

/// True when the entry was recorded with full-catalog scope. Legacy entries
/// (no scope field) are recognized by any row outside TOP_VARIANTS.
pub fn entry_is_full_scope(entry: &FixingEntry) -> bool {
    if let Some(n) = entry.scope_catalog_variants {
        return n == crate::catalog::CATALOG.len();
    }
    entry.rows.iter().any(|r| {
        !TOP_VARIANTS
            .iter()
            .any(|(g, v)| *g == r.gpu && *v == r.variant)
    })
}

/// Serialize an entry with additive scope fields derived from stored rows.
/// Persisted JSON keeps the original schema (legacy entries unchanged); these
/// fields exist only in API responses.
pub fn entry_scope_json(entry: &FixingEntry) -> serde_json::Value {
    let mut value = serde_json::to_value(entry).unwrap_or(serde_json::Value::Null);
    if let Some(obj) = value.as_object_mut() {
        obj.insert("variantCount".to_string(), serde_json::json!(entry_variant_count(entry)));
        obj.insert(
            "catalogVariantCount".to_string(),
            serde_json::json!(crate::catalog::CATALOG.len()),
        );
        obj.insert(
            "absentVariantCount".to_string(),
            serde_json::json!(entry_absent_variant_count(entry)),
        );
        obj.insert("fullScope".to_string(), serde_json::json!(entry_is_full_scope(entry)));
    }
    value
}

/// Scope summary derived from stored entries at request time. `firstFullScopeEntryAt`
/// is the recordedAt of the first full-catalog entry (null until one exists), so
/// copy never hardcodes a guessed date.
pub fn scope_summary(entries: &[FixingEntry]) -> serde_json::Value {
    let catalog_variants = crate::catalog::CATALOG.len();
    let first_full_idx = entries.iter().position(entry_is_full_scope);
    let latest = entries.last();
    let latest_variant_count = latest.map(entry_variant_count);
    let latest_coverage_pct = latest_variant_count.map(|n| {
        ((n as f64 / catalog_variants as f64) * 10_000.0).round() / 100.0
    });
    serde_json::json!({
        "catalogVariantCount": catalog_variants,
        "earlierScopeVariantCount": TOP_VARIANTS.len(),
        "firstFullScopeEntryAt": first_full_idx.map(|i| entries[i].recorded_at.clone()),
        "entriesBeforeFullScope": first_full_idx.unwrap_or(entries.len()),
        "latestVariantCount": latest_variant_count,
        "latestAbsentVariantCount": latest.map(entry_absent_variant_count),
        "latestCoveragePct": latest_coverage_pct,
        "note": "Fixings attempt every catalog variant; variants without a comparable quote at fixing time are absent from that entry and are never invented or carried forward. Earlier entries cover only the 6 top variants. History is never backfilled."
    })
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
        scope_catalog_variants: Some(crate::catalog::CATALOG.len()),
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

pub fn clamp_interval_secs(raw: Option<u64>) -> u64 {
    raw.unwrap_or(DEFAULT_FIXING_INTERVAL_SECS)
        .max(MIN_FIXING_INTERVAL_SECS)
}

pub fn fixing_interval_secs_from_env() -> u64 {
    let raw = std::env::var("FIXING_INTERVAL_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());
    clamp_interval_secs(raw)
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

    #[test]
    fn fixing_scope_is_catalog_derived_and_covers_all_50_variants() {
        let pairs = fixing_scope_pairs();
        let expected: Vec<(String, String)> = crate::catalog::CATALOG
            .iter()
            .map(|v| (v.gpu.to_string(), v.variant.to_string()))
            .collect();
        assert_eq!(pairs, expected);
        assert_eq!(pairs.len(), 50);
        assert_eq!(crate::catalog::CATALOG.len(), 50);
    }

    #[test]
    fn full_catalog_rows_hash_chain_and_absent_variants_are_counted() {
        // One row per catalog variant except three deliberately absent ones.
        let absent = [("GH200", "standard"), ("A10", "standard"), ("A100", "PCIe-40GB")];
        let rows: Vec<FixingRow> = crate::catalog::CATALOG
            .iter()
            .enumerate()
            .filter(|(_, v)| !absent.iter().any(|(g, va)| *g == v.gpu && *va == v.variant))
            .map(|(i, v)| FixingRow {
                gpu: v.gpu.to_string(),
                variant: v.variant.to_string(),
                provider: "Fixture".into(),
                price_per_hour_usd: 1.0 + i as f64 * 0.01,
                total_168h: (1.0 + i as f64 * 0.01) * 168.0,
                checked_at: "2026-12-25T00:00:00Z".into(),
            })
            .collect();
        assert_eq!(rows.len(), 47);
        let mut chain = Vec::new();
        let entry = append_fixing_entry(&mut chain, rows, "2026-12-25T00:00:00Z".into()).unwrap();
        assert_eq!(entry_variant_count(&entry), 47);
        assert_eq!(entry_absent_variant_count(&entry), 3);
        assert!(entry_is_full_scope(&entry));
        assert_eq!(entry.scope_catalog_variants, Some(50));
        assert!(verify_chain(&chain));
        let api = entry_scope_json(&entry);
        assert_eq!(api["variantCount"], 47);
        assert_eq!(api["catalogVariantCount"], 50);
        assert_eq!(api["absentVariantCount"], 3);
        assert_eq!(api["fullScope"], true);
        let summary = scope_summary(&chain);
        assert_eq!(summary["firstFullScopeEntryAt"], "2026-12-25T00:00:00Z");
        assert_eq!(summary["entriesBeforeFullScope"], 0);
        assert_eq!(summary["latestVariantCount"], 47);
        assert_eq!(summary["latestAbsentVariantCount"], 3);
    }

    const LEGACY_CHAIN_FIXTURE: &str = r#"[
{"id":"336784f3-6c41-4a98-b293-550df4a6194e","recordedAt":"2026-12-24T17:46:37Z","rows":[{"gpu":"H100","variant":"SXM","provider":"RunPod Community","pricePerHourUsd":2.69,"total168h":451.92,"checkedAt":"2026-12-24T17:46:35Z"},{"gpu":"H200","variant":"SXM","provider":"RunPod Community","pricePerHourUsd":3.59,"total168h":603.12,"checkedAt":"2026-12-24T17:46:35Z"},{"gpu":"B200","variant":"SXM","provider":"RunPod Community","pricePerHourUsd":5.98,"total168h":1004.64,"checkedAt":"2026-12-24T17:46:35Z"},{"gpu":"A100","variant":"PCIe-80GB","provider":"Vast.ai","pricePerHourUsd":0.86,"total168h":143.73,"checkedAt":"2026-12-24T17:46:36Z"},{"gpu":"RTX4090","variant":"standard","provider":"RunPod Community","pricePerHourUsd":0.34,"total168h":57.12,"checkedAt":"2026-12-24T17:46:35Z"},{"gpu":"RTX5090","variant":"standard","provider":"Vast.ai","pricePerHourUsd":0.47,"total168h":78.57,"checkedAt":"2026-12-24T17:46:36Z"}],"prevHash":"0000000000000000000000000000000000000000000000000000000000000000","hash":"e1fa7f096b76d2d35df23ea124538823585bb2ce62a38945fb33ebf5185d7f44"},
{"id":"b8c61f32-a15b-4c1b-a908-3e98167680ba","recordedAt":"2026-12-24T18:49:15Z","rows":[{"gpu":"H100","variant":"SXM","provider":"Vast.ai","pricePerHourUsd":2.34,"total168h":392.37,"checkedAt":"2026-12-24T18:49:15Z"},{"gpu":"H200","variant":"SXM","provider":"Vast.ai","pricePerHourUsd":3.28,"total168h":550.91,"checkedAt":"2026-12-24T18:49:15Z"},{"gpu":"B200","variant":"SXM","provider":"RunPod Community","pricePerHourUsd":5.98,"total168h":1004.64,"checkedAt":"2026-12-24T18:49:14Z"},{"gpu":"A100","variant":"PCIe-80GB","provider":"Vast.ai","pricePerHourUsd":0.84,"total168h":141.79,"checkedAt":"2026-12-24T18:49:15Z"},{"gpu":"RTX4090","variant":"standard","provider":"Vast.ai","pricePerHourUsd":0.31,"total168h":51.77,"checkedAt":"2026-12-24T18:49:15Z"},{"gpu":"RTX5090","variant":"standard","provider":"Vast.ai","pricePerHourUsd":0.47,"total168h":78.65,"checkedAt":"2026-12-24T18:49:15Z"}],"prevHash":"e1fa7f096b76d2d35df23ea124538823585bb2ce62a38945fb33ebf5185d7f44","hash":"33051b28835dcacc10127b77d724fe93911ce255a3ea9d1ef26197608b990925"}
]"#;

    #[test]
    fn legacy_six_variant_chain_fixture_still_verifies_and_serializes_compatibly() {
        let entries: Vec<FixingEntry> = serde_json::from_str(LEGACY_CHAIN_FIXTURE).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(verify_chain(&entries));
        assert!(entries.iter().all(|e| e.scope_catalog_variants.is_none()));
        assert!(entries.iter().all(|e| !entry_is_full_scope(e)));
        assert_eq!(entry_variant_count(&entries[0]), 6);
        assert_eq!(entry_absent_variant_count(&entries[0]), 44);
        // Persisted serialization of legacy entries must not gain new fields.
        let serialized = serde_json::to_string(&entries[0]).unwrap();
        assert!(!serialized.contains("scopeCatalogVariants"));
        assert_eq!(entries[0].hash, "e1fa7f096b76d2d35df23ea124538823585bb2ce62a38945fb33ebf5185d7f44");
        let summary = scope_summary(&entries);
        assert!(summary["firstFullScopeEntryAt"].is_null());
        assert_eq!(summary["entriesBeforeFullScope"], 2);
        assert_eq!(summary["latestVariantCount"], 6);
        // Appending a new full-catalog entry after legacy entries keeps chain valid.
        let mut chain = entries;
        let mut rows = sample_rows(2.5);
        rows.push(FixingRow {
            gpu: "L40".into(),
            variant: "standard".into(),
            provider: "Fixture".into(),
            price_per_hour_usd: 1.0,
            total_168h: 168.0,
            checked_at: "2026-12-25T00:00:00Z".into(),
        });
        let new_entry = append_fixing_entry(&mut chain, rows, "2026-12-25T00:00:00Z".into()).unwrap();
        assert!(verify_chain(&chain));
        assert_eq!(new_entry.prev_hash, "33051b28835dcacc10127b77d724fe93911ce255a3ea9d1ef26197608b990925");
        let summary = scope_summary(&chain);
        assert_eq!(summary["firstFullScopeEntryAt"], "2026-12-25T00:00:00Z");
        assert_eq!(summary["entriesBeforeFullScope"], 2);
    }

    #[test]
    fn interval_clamp_unchanged() {
        assert_eq!(clamp_interval_secs(None), DEFAULT_FIXING_INTERVAL_SECS);
        assert_eq!(clamp_interval_secs(Some(1)), MIN_FIXING_INTERVAL_SECS);
        assert_eq!(clamp_interval_secs(Some(59)), MIN_FIXING_INTERVAL_SECS);
        assert_eq!(clamp_interval_secs(Some(60)), 60);
        assert_eq!(clamp_interval_secs(Some(7200)), 7200);
        assert_eq!(DEFAULT_FIXING_INTERVAL_SECS, 3600);
        assert_eq!(MIN_FIXING_INTERVAL_SECS, 60);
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
