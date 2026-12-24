//! Verdict-accuracy log: periodic snapshot of the quoted cheapest verdict and
//! later recheck of the same query, persisted as an append-only SHA-256
//! hash-chained JSON log. History starts from zero — nothing is backfilled.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::receipts::new_receipt_id;
use crate::x402::rfc3339_from_unix;

pub const GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
pub const DEFAULT_INTERVAL_SECS: u64 = 3600;
pub const MIN_INTERVAL_SECS: u64 = 60;
/// Retention cap. With all 50 catalog variants tracked hourly, one cycle adds
/// at most 50 snapshots + 50 rechecks (~100 records/hour, ~90KB/hour measured
/// at ~900 bytes/record pretty JSON); 4000 records is ~40 hours (~3.6MB).
pub const MAX_RECORDS: usize = 4000;
pub const SMALL_SAMPLE_THRESHOLD: usize = 5;
pub const DEFAULT_QUERY_GPU: &str = "H100";
pub const DEFAULT_QUERY_VARIANT: &str = "SXM";
pub const DEFAULT_QUERY_BILLING: &str = "on-demand";
pub const DEFAULT_QUERY_HOURS: u64 = 168;

/// Verdict-accuracy scope: every catalog variant at 168h on-demand, derived
/// from the same catalog list the fixing sweep uses. Variants with no
/// comparable quote at snapshot time are simply not snapshotted (never invented).
pub fn scope_pairs() -> Vec<(String, String)> {
    crate::fixing::fixing_scope_pairs()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VerdictRecord {
    pub id: String,
    /// "snapshot" or "recheck"
    pub kind: String,
    pub recorded_at: String,
    pub gpu: String,
    pub variant: String,
    pub billing: String,
    pub hours: u64,
    /// Quoted cheapest verdict (present on snapshots and carried on rechecks).
    pub provider: Option<String>,
    pub price_per_hour_usd: Option<f64>,
    pub total_usd: Option<f64>,
    pub checked_at: Option<String>,
    pub source_type: Option<String>,
    pub freshness: Value,
    /// Recheck fields (present on kind == "recheck").
    pub snapshot_id: Option<String>,
    pub still_holds: Option<bool>,
    pub recheck_provider: Option<String>,
    pub recheck_price_per_hour_usd: Option<f64>,
    /// recheck price - quoted price (USD/hour). Positive means the recheck
    /// cheapest is more expensive than the quoted cheapest.
    pub price_delta_usd: Option<f64>,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CheapestQuote {
    pub provider: String,
    pub price_per_hour_usd: f64,
    pub total_usd: f64,
    pub checked_at: String,
    pub source_type: String,
    pub freshness: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecheckOutcome {
    pub still_holds: bool,
    pub recheck_provider: Option<String>,
    pub recheck_price_per_hour_usd: Option<f64>,
    pub price_delta_usd: Option<f64>,
}

fn cents(v: f64) -> i64 {
    (v * 100.0).round() as i64
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c == '|' || c == ';' || c == '\n' || c == '\r' { ' ' } else { c })
        .collect()
}

fn opt_str(v: &Option<String>) -> String {
    v.as_deref().map(clean).unwrap_or_default()
}

fn opt_cents(v: Option<f64>) -> String {
    v.map(cents).map(|c| c.to_string()).unwrap_or_default()
}

fn freshness_field(freshness: &Value, key: &str) -> String {
    match freshness.get(key) {
        Some(Value::String(s)) => clean(s),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// Canonical pipe-delimited representation of every hashed field.
pub fn canonical_record(record: &VerdictRecord) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        clean(&record.id),
        clean(&record.kind),
        clean(&record.recorded_at),
        clean(&record.gpu),
        clean(&record.variant),
        clean(&record.billing),
        record.hours,
        opt_str(&record.provider),
        opt_cents(record.price_per_hour_usd),
        opt_cents(record.total_usd),
        opt_str(&record.checked_at),
        opt_str(&record.source_type),
        freshness_field(&record.freshness, "status"),
        freshness_field(&record.freshness, "ageSeconds"),
        freshness_field(&record.freshness, "thresholdSeconds"),
        freshness_field(&record.freshness, "sourceType"),
        opt_str(&record.snapshot_id),
        record
            .still_holds
            .map(|b| b.to_string())
            .unwrap_or_default(),
        opt_str(&record.recheck_provider),
        opt_cents(record.recheck_price_per_hour_usd),
        opt_cents(record.price_delta_usd),
        clean(&record.prev_hash),
        clean(&record.hash),
    )
}

/// Hash excludes `hash` itself and covers `prevHash` plus every other field.
pub fn compute_hash(prev_hash: &str, record: &VerdictRecord) -> String {
    let mut unsigned = record.clone();
    unsigned.prev_hash = prev_hash.to_string();
    unsigned.hash = String::new();
    let canonical = canonical_record(&unsigned);
    let input = format!("{prev_hash}|{canonical}");
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn is_64_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn verify_chain(entries: &[VerdictRecord]) -> bool {
    for (i, entry) in entries.iter().enumerate() {
        if !is_64_hex(&entry.hash) || !is_64_hex(&entry.prev_hash) {
            return false;
        }
        if compute_hash(&entry.prev_hash, entry) != entry.hash {
            return false;
        }
        if i > 0 && entry.prev_hash != entries[i - 1].hash {
            return false;
        }
    }
    true
}

fn push_record(entries: &mut Vec<VerdictRecord>, mut record: VerdictRecord) -> VerdictRecord {
    let prev_hash = entries
        .last()
        .map(|e| e.hash.clone())
        .unwrap_or_else(|| GENESIS_PREV_HASH.to_string());
    record.prev_hash = prev_hash.clone();
    record.hash = compute_hash(&prev_hash, &record);
    entries.push(record.clone());
    if entries.len() > MAX_RECORDS {
        let excess = entries.len() - MAX_RECORDS;
        entries.drain(0..excess);
    }
    record
}

pub fn append_snapshot(
    entries: &mut Vec<VerdictRecord>,
    gpu: &str,
    variant: &str,
    billing: &str,
    hours: u64,
    quote: &CheapestQuote,
    recorded_at: String,
) -> Result<VerdictRecord, String> {
    let record = VerdictRecord {
        id: new_receipt_id()?,
        kind: "snapshot".to_string(),
        recorded_at,
        gpu: gpu.to_string(),
        variant: variant.to_string(),
        billing: billing.to_string(),
        hours,
        provider: Some(quote.provider.clone()),
        price_per_hour_usd: Some(quote.price_per_hour_usd),
        total_usd: Some(quote.total_usd),
        checked_at: Some(quote.checked_at.clone()),
        source_type: Some(quote.source_type.clone()),
        freshness: quote.freshness.clone(),
        snapshot_id: None,
        still_holds: None,
        recheck_provider: None,
        recheck_price_per_hour_usd: None,
        price_delta_usd: None,
        prev_hash: String::new(),
        hash: String::new(),
    };
    Ok(push_record(entries, record))
}

/// Pure recheck comparison logic. `current` is the current cheapest comparable
/// quote for the same query, or None when no comparable quote exists now.
pub fn evaluate_recheck(snapshot: &VerdictRecord, current: Option<&CheapestQuote>) -> RecheckOutcome {
    let Some(current) = current else {
        return RecheckOutcome {
            still_holds: false,
            recheck_provider: None,
            recheck_price_per_hour_usd: None,
            price_delta_usd: None,
        };
    };
    let quoted_provider = snapshot.provider.as_deref().unwrap_or("");
    let quoted_price = snapshot.price_per_hour_usd;
    let same_provider = quoted_provider.eq_ignore_ascii_case(&current.provider);
    let same_price = quoted_price
        .map(|p| cents(p) == cents(current.price_per_hour_usd))
        .unwrap_or(false);
    let delta = quoted_price
        .map(|p| (cents(current.price_per_hour_usd) - cents(p)) as f64 / 100.0);
    RecheckOutcome {
        still_holds: same_provider && same_price,
        recheck_provider: Some(current.provider.clone()),
        recheck_price_per_hour_usd: Some(current.price_per_hour_usd),
        price_delta_usd: delta,
    }
}

pub fn append_recheck(
    entries: &mut Vec<VerdictRecord>,
    snapshot: &VerdictRecord,
    outcome: &RecheckOutcome,
    recorded_at: String,
) -> Result<VerdictRecord, String> {
    let record = VerdictRecord {
        id: new_receipt_id()?,
        kind: "recheck".to_string(),
        recorded_at,
        gpu: snapshot.gpu.clone(),
        variant: snapshot.variant.clone(),
        billing: snapshot.billing.clone(),
        hours: snapshot.hours,
        provider: snapshot.provider.clone(),
        price_per_hour_usd: snapshot.price_per_hour_usd,
        total_usd: snapshot.total_usd,
        checked_at: snapshot.checked_at.clone(),
        source_type: snapshot.source_type.clone(),
        freshness: snapshot.freshness.clone(),
        snapshot_id: Some(snapshot.id.clone()),
        still_holds: Some(outcome.still_holds),
        recheck_provider: outcome.recheck_provider.clone(),
        recheck_price_per_hour_usd: outcome.recheck_price_per_hour_usd,
        price_delta_usd: outcome.price_delta_usd,
        prev_hash: String::new(),
        hash: String::new(),
    };
    Ok(push_record(entries, record))
}

/// Extract the cheapest comparable quote from a comparison JSON payload.
pub fn cheapest_from_comparison(comparison: &Value) -> Option<CheapestQuote> {
    let first = comparison
        .get("quotes")
        .and_then(Value::as_array)
        .and_then(|q| q.first())?;
    Some(CheapestQuote {
        provider: first.get("provider")?.as_str()?.to_string(),
        price_per_hour_usd: first.get("pricePerHourUsd")?.as_f64()?,
        total_usd: first.get("totalUsd")?.as_f64()?,
        checked_at: first.get("checkedAt")?.as_str()?.to_string(),
        source_type: first.get("sourceType")?.as_str()?.to_string(),
        freshness: first.get("freshness").cloned().unwrap_or(Value::Null),
    })
}

/// Snapshot ids that have not been rechecked yet (oldest first, capped).
pub fn pending_snapshots(entries: &[VerdictRecord]) -> Vec<VerdictRecord> {
    let rechecked: Vec<&str> = entries
        .iter()
        .filter(|e| e.kind == "recheck")
        .filter_map(|e| e.snapshot_id.as_deref())
        .collect();
    entries
        .iter()
        .filter(|e| e.kind == "snapshot")
        .filter(|e| !rechecked.contains(&e.id.as_str()))
        .cloned()
        .collect()
}

/// True when a new snapshot for this query should be recorded at `now_unix`.
pub fn should_snapshot(
    entries: &[VerdictRecord],
    gpu: &str,
    variant: &str,
    billing: &str,
    hours: u64,
    now_unix: i64,
    interval_secs: u64,
) -> bool {
    let last = entries.iter().rev().find(|e| {
        e.kind == "snapshot"
            && e.gpu.eq_ignore_ascii_case(gpu)
            && e.variant.eq_ignore_ascii_case(variant)
            && e.billing.eq_ignore_ascii_case(billing)
            && e.hours == hours
    });
    match last {
        None => true,
        Some(last) => match crate::fixing::rfc3339_to_unix(&last.recorded_at) {
            Some(ts) => now_unix - ts >= interval_secs as i64,
            None => true,
        },
    }
}

pub fn interval_secs_from_env() -> u64 {
    std::env::var("VERDICT_ACCURACY_INTERVAL_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_INTERVAL_SECS)
        .max(MIN_INTERVAL_SECS)
}

#[derive(Clone)]
pub struct VerdictAccuracyStore {
    path: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
}

impl VerdictAccuracyStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Arc::new(path.into()),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn from_env() -> Self {
        let path = std::env::var("VERDICT_ACCURACY_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "data/verdict-accuracy.json".to_string());
        Self::new(path)
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    async fn read_all(&self) -> Result<Vec<VerdictRecord>, String> {
        match tokio::fs::read_to_string(self.path()).await {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Ok(Vec::new());
                }
                serde_json::from_str::<Vec<VerdictRecord>>(&raw)
                    .map_err(|e| format!("verdict accuracy file invalid: {e}"))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(format!("failed to read verdict accuracy file: {err}")),
        }
    }

    async fn write_all(&self, entries: &[VerdictRecord]) -> Result<(), String> {
        if let Some(dir) = self.path().parent() {
            if !dir.as_os_str().is_empty() {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| format!("failed to create verdict accuracy dir: {e}"))?;
            }
        }
        let bytes = serde_json::to_vec_pretty(entries)
            .map_err(|e| format!("failed to serialize verdict accuracy log: {e}"))?;
        let tmp = self.path().with_extension("json.tmp");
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
                .map_err(|e| format!("failed to create temp verdict accuracy file: {e}"))?;
            file.write_all(&bytes)
                .await
                .map_err(|e| format!("failed to write temp verdict accuracy file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("failed to sync temp verdict accuracy file: {e}"))?;
            Ok::<(), String>(())
        }
        .await;
        if let Err(err) = write_result {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err);
        }
        tokio::fs::rename(&tmp, self.path())
            .await
            .map_err(|e| format!("failed to replace verdict accuracy file: {e}"))?;
        Ok(())
    }

    pub async fn list(&self) -> Result<Vec<VerdictRecord>, String> {
        let _guard = self.lock.lock().await;
        self.read_all().await
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub async fn record_snapshot_if_due(
        &self,
        gpu: &str,
        variant: &str,
        billing: &str,
        hours: u64,
        quote: &CheapestQuote,
        now_unix: i64,
        interval_secs: u64,
    ) -> Result<Option<VerdictRecord>, String> {
        let _guard = self.lock.lock().await;
        let mut entries = self.read_all().await?;
        if !should_snapshot(&entries, gpu, variant, billing, hours, now_unix, interval_secs) {
            return Ok(None);
        }
        let record = append_snapshot(
            &mut entries,
            gpu,
            variant,
            billing,
            hours,
            quote,
            rfc3339_from_unix(now_unix),
        )?;
        self.write_all(&entries).await?;
        Ok(Some(record))
    }

    #[cfg(test)]
    pub async fn record_recheck(
        &self,
        snapshot_id: &str,
        current: Option<&CheapestQuote>,
        now_unix: i64,
    ) -> Result<Option<VerdictRecord>, String> {
        let _guard = self.lock.lock().await;
        let mut entries = self.read_all().await?;
        let Some(snapshot) = entries
            .iter()
            .find(|e| e.kind == "snapshot" && e.id == snapshot_id)
            .cloned()
        else {
            return Ok(None);
        };
        let already = entries
            .iter()
            .any(|e| e.kind == "recheck" && e.snapshot_id.as_deref() == Some(snapshot_id));
        if already {
            return Ok(None);
        }
        let outcome = evaluate_recheck(&snapshot, current);
        let record = append_recheck(&mut entries, &snapshot, &outcome, rfc3339_from_unix(now_unix))?;
        self.write_all(&entries).await?;
        Ok(Some(record))
    }

    /// One batch cycle: resolve every pending snapshot against `current` (a
    /// missing entry means no comparable quote now, recorded honestly as
    /// stillHolds=false with nulls), then snapshot every due variant in
    /// `scope_pairs` that has a current cheapest quote. Persists at most once.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_cycle(
        &self,
        scope_pairs: &[(String, String)],
        billing: &str,
        hours: u64,
        current: &[(String, String, CheapestQuote)],
        now_unix: i64,
        interval_secs: u64,
    ) -> Result<usize, String> {
        let _guard = self.lock.lock().await;
        let mut entries = self.read_all().await?;
        let now_text = rfc3339_from_unix(now_unix);
        let current_map: HashMap<(String, String), &CheapestQuote> = current
            .iter()
            .map(|(gpu, variant, quote)| ((gpu.to_ascii_lowercase(), variant.to_ascii_lowercase()), quote))
            .collect();
        let mut appended = 0usize;
        let pending = pending_snapshots(&entries);
        for snap in pending {
            if !snap.billing.eq_ignore_ascii_case(billing) || snap.hours != hours {
                continue;
            }
            let key = (snap.gpu.to_ascii_lowercase(), snap.variant.to_ascii_lowercase());
            let current_quote = current_map.get(&key).copied();
            let outcome = evaluate_recheck(&snap, current_quote);
            append_recheck(&mut entries, &snap, &outcome, now_text.clone())?;
            appended += 1;
        }
        for (gpu, variant) in scope_pairs {
            if !should_snapshot(&entries, gpu, variant, billing, hours, now_unix, interval_secs) {
                continue;
            }
            let key = (gpu.to_ascii_lowercase(), variant.to_ascii_lowercase());
            let Some(quote) = current_map.get(&key) else {
                continue;
            };
            append_snapshot(&mut entries, gpu, variant, billing, hours, quote, now_text.clone())?;
            appended += 1;
        }
        if appended > 0 {
            self.write_all(&entries).await?;
        }
        Ok(appended)
    }
}

/// JSON payload for `GET /api/verdict-accuracy`. Counts and accuracy come only
/// from real logged records; accuracy is null until at least one recheck exists.
/// Existing summary fields are unchanged; per-variant/per-provider breakdowns,
/// pending/resolved counts, scope metadata, and smallSample flags are additive.
pub fn summary_json(entries: &[VerdictRecord], interval_secs: u64) -> Value {
    let snapshot_count = entries.iter().filter(|e| e.kind == "snapshot").count();
    let rechecks: Vec<&VerdictRecord> = entries.iter().filter(|e| e.kind == "recheck").collect();
    let recheck_count = rechecks.len();
    let holds_count = rechecks
        .iter()
        .filter(|e| e.still_holds == Some(true))
        .count();
    let accuracy = if recheck_count == 0 {
        Value::Null
    } else {
        json!((holds_count as f64 / recheck_count as f64 * 10000.0).round() / 10000.0)
    };
    let accuracy_pct = if recheck_count == 0 {
        Value::Null
    } else {
        json!((holds_count as f64 / recheck_count as f64 * 10000.0).round() / 100.0)
    };
    let history_begins_at = entries.first().map(|e| json!(e.recorded_at)).unwrap_or(Value::Null);
    let chain_valid = verify_chain(entries);
    let pending = pending_snapshots(entries);
    let pending_snapshot_count = pending.len();
    let resolved_ids: HashSet<&str> = rechecks
        .iter()
        .filter_map(|e| e.snapshot_id.as_deref())
        .collect();
    let resolved_snapshot_count = entries
        .iter()
        .filter(|e| e.kind == "snapshot" && resolved_ids.contains(e.id.as_str()))
        .count();
    let small_sample = recheck_count > 0 && recheck_count < SMALL_SAMPLE_THRESHOLD;

    let scope_pairs_list = scope_pairs();
    let catalog_variants = crate::catalog::CATALOG.len();
    let first_full_scope_at = entries
        .iter()
        .filter(|e| e.kind == "snapshot")
        .find(|e| {
            !(e.gpu.eq_ignore_ascii_case(DEFAULT_QUERY_GPU)
                && e.variant.eq_ignore_ascii_case(DEFAULT_QUERY_VARIANT))
        })
        .map(|e| e.recorded_at.clone());
    let distinct_pairs = |kind: &str| -> HashSet<(String, String)> {
        entries
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| (e.gpu.to_ascii_lowercase(), e.variant.to_ascii_lowercase()))
            .collect()
    };
    let snapshot_pairs = distinct_pairs("snapshot");
    let recheck_pairs = distinct_pairs("recheck");

    // Per-variant breakdown: every catalog pair in scope order (zeros when no
    // records yet) plus any extra query pairs found in records.
    let mut breakdown_pairs: Vec<(String, String)> = scope_pairs_list.clone();
    for e in entries {
        if !breakdown_pairs
            .iter()
            .any(|(g, v)| g.eq_ignore_ascii_case(&e.gpu) && v.eq_ignore_ascii_case(&e.variant))
        {
            breakdown_pairs.push((e.gpu.clone(), e.variant.clone()));
        }
    }
    let mut by_variant: Vec<Value> = Vec::new();
    for (gpu, variant) in &breakdown_pairs {
        let matches_query = |e: &&VerdictRecord| {
            e.gpu.eq_ignore_ascii_case(gpu)
                && e.variant.eq_ignore_ascii_case(variant)
                && e.billing.eq_ignore_ascii_case(DEFAULT_QUERY_BILLING)
                && e.hours == DEFAULT_QUERY_HOURS
        };
        let snaps: Vec<&VerdictRecord> = entries
            .iter()
            .filter(|e| e.kind == "snapshot")
            .filter(matches_query)
            .collect();
        let recs: Vec<&VerdictRecord> = entries
            .iter()
            .filter(|e| e.kind == "recheck")
            .filter(matches_query)
            .collect();
        let n = recs.len();
        let holds = recs.iter().filter(|e| e.still_holds == Some(true)).count();
        let pending_n = snaps
            .iter()
            .filter(|s| !resolved_ids.contains(s.id.as_str()))
            .count();
        let acc = if n == 0 {
            Value::Null
        } else {
            json!((holds as f64 / n as f64 * 10000.0).round() / 10000.0)
        };
        let acc_pct = if n == 0 {
            Value::Null
        } else {
            json!((holds as f64 / n as f64 * 10000.0).round() / 100.0)
        };
        by_variant.push(json!({
            "gpu": gpu,
            "variant": variant,
            "billing": DEFAULT_QUERY_BILLING,
            "hours": DEFAULT_QUERY_HOURS,
            "snapshotCount": snaps.len(),
            "recheckCount": n,
            "holdsCount": holds,
            "pendingCount": pending_n,
            "accuracy": acc,
            "accuracyPct": acc_pct,
            "smallSample": n > 0 && n < SMALL_SAMPLE_THRESHOLD,
        }));
    }

    // Per-provider accuracy: counts only where logged records support it.
    let mut providers: Vec<String> = crate::compare::provider_names();
    for e in entries {
        for candidate in [e.provider.as_deref(), e.recheck_provider.as_deref()].into_iter().flatten() {
            if !candidate.is_empty() && !providers.iter().any(|p| p.eq_ignore_ascii_case(candidate)) {
                providers.push(candidate.to_string());
            }
        }
    }
    let mut by_provider: Vec<Value> = Vec::new();
    for provider in providers {
        let quoted_snapshots = entries
            .iter()
            .filter(|e| e.kind == "snapshot")
            .filter(|e| e.provider.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&provider)))
            .count();
        let resolved: Vec<&VerdictRecord> = rechecks
            .iter()
            .filter(|e| e.provider.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&provider)))
            .copied()
            .collect();
        let n = resolved.len();
        let holds = resolved.iter().filter(|e| e.still_holds == Some(true)).count();
        let recheck_cheapest_count = rechecks
            .iter()
            .filter(|e| {
                e.recheck_provider
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(&provider))
            })
            .count();
        let acc = if n == 0 {
            Value::Null
        } else {
            json!((holds as f64 / n as f64 * 10000.0).round() / 10000.0)
        };
        let acc_pct = if n == 0 {
            Value::Null
        } else {
            json!((holds as f64 / n as f64 * 10000.0).round() / 100.0)
        };
        by_provider.push(json!({
            "provider": provider,
            "quotedSnapshotCount": quoted_snapshots,
            "resolvedCount": n,
            "holdsCount": holds,
            "recheckCheapestCount": recheck_cheapest_count,
            "accuracy": acc,
            "accuracyPct": acc_pct,
            "smallSample": n > 0 && n < SMALL_SAMPLE_THRESHOLD,
            "insufficientSample": n == 0,
        }));
    }

    json!({
        "kind": "verdict_accuracy",
        "distinctFrom": "/api/accuracy (inference parser/model accuracy; this endpoint tracks quoted cheapest verdict rechecks)",
        "chainAlgorithm": "sha256",
        "chainValid": chain_valid,
        "snapshotCount": snapshot_count,
        "recheckCount": recheck_count,
        "holdsCount": holds_count,
        "accuracy": accuracy,
        "accuracyPct": accuracy_pct,
        "smallSample": small_sample,
        "pendingSnapshotCount": pending_snapshot_count,
        "resolvedSnapshotCount": resolved_snapshot_count,
        "historyBeginsAt": history_begins_at,
        "intervalSecs": interval_secs,
        "scope": {
            "catalogVariantCount": catalog_variants,
            "scopeVariantCount": scope_pairs_list.len(),
            "billing": DEFAULT_QUERY_BILLING,
            "hours": DEFAULT_QUERY_HOURS,
            "variantsWithSnapshots": snapshot_pairs.len(),
            "variantsWithRechecks": recheck_pairs.len(),
            "firstFullScopeAt": first_full_scope_at,
            "legacyQuery": {
                "gpu": DEFAULT_QUERY_GPU,
                "variant": DEFAULT_QUERY_VARIANT,
                "billing": DEFAULT_QUERY_BILLING,
                "hours": DEFAULT_QUERY_HOURS
            },
            "note": "Verdict accuracy snapshots the quoted cheapest comparable verdict for all 50 catalog variants at 168h on-demand (variants with no comparable quote are not snapshotted). Earlier history covers only H100 SXM on-demand 168h and remains valid and counted; firstFullScopeAt is derived from stored records (null until a non-legacy snapshot exists). No history is backfilled."
        },
        "byVariant": by_variant,
        "byProvider": by_provider,
        "records": entries,
        "note": "Verdict accuracy is computed only from logged snapshot/recheck pairs. History starts from zero with no backfill; accuracy is null until the first recheck is recorded (and per-variant/per-provider accuracy is null with n=0). stillHolds means the same provider was still the cheapest at the same price at recheck time; priceDeltaUsd is recheckPrice - quotedPrice. Every percentage is accompanied by n (holds/rechecks); smallSample marks n<5."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(provider: &str, price: f64) -> CheapestQuote {
        CheapestQuote {
            provider: provider.to_string(),
            price_per_hour_usd: price,
            total_usd: price * 168.0,
            checked_at: "2026-12-24T12:00:00Z".to_string(),
            source_type: "live-api".to_string(),
            freshness: json!({
                "status": "fresh",
                "ageSeconds": 60,
                "thresholdSeconds": 3600,
                "sourceType": "live-api",
                "checkedAt": "2026-12-24T12:00:00Z",
                "checkedDate": "2026-12-24"
            }),
        }
    }

    fn snapshot_entry(price: f64) -> VerdictRecord {
        let mut entries = Vec::new();
        append_snapshot(
            &mut entries,
            "H100",
            "SXM",
            "on-demand",
            168,
            &quote("RunPod Secure", price),
            "2026-12-24T12:00:00Z".to_string(),
        )
        .unwrap()
    }

    #[test]
    fn snapshot_record_shape_and_freshness() {
        let snap = snapshot_entry(2.5);
        assert_eq!(snap.kind, "snapshot");
        assert_eq!(snap.gpu, "H100");
        assert_eq!(snap.variant, "SXM");
        assert_eq!(snap.billing, "on-demand");
        assert_eq!(snap.hours, 168);
        assert_eq!(snap.provider.as_deref(), Some("RunPod Secure"));
        assert_eq!(snap.price_per_hour_usd, Some(2.5));
        assert_eq!(snap.total_usd, Some(420.0));
        assert_eq!(snap.checked_at.as_deref(), Some("2026-12-24T12:00:00Z"));
        assert_eq!(snap.source_type.as_deref(), Some("live-api"));
        assert_eq!(snap.freshness["status"], "fresh");
        assert_eq!(snap.freshness["sourceType"], "live-api");
        assert_eq!(snap.prev_hash, GENESIS_PREV_HASH);
        assert_eq!(snap.hash.len(), 64);
        assert_eq!(compute_hash(&snap.prev_hash, &snap), snap.hash);
        assert!(verify_chain(std::slice::from_ref(&snap)));
    }

    #[test]
    fn recheck_logic_holds_and_price_delta_fixtures() {
        let snap = snapshot_entry(2.5);
        // Same provider, same price -> still holds, delta 0.
        let same = evaluate_recheck(&snap, Some(&quote("RunPod Secure", 2.5)));
        assert!(same.still_holds);
        assert_eq!(same.price_delta_usd, Some(0.0));
        assert_eq!(same.recheck_provider.as_deref(), Some("RunPod Secure"));

        // Same provider, price increased -> no longer holds, positive delta.
        let up = evaluate_recheck(&snap, Some(&quote("RunPod Secure", 2.75)));
        assert!(!up.still_holds);
        assert_eq!(up.price_delta_usd, Some(0.25));

        // Different provider cheaper -> no longer holds, negative delta.
        let cheaper = evaluate_recheck(&snap, Some(&quote("Vast.ai", 2.0)));
        assert!(!cheaper.still_holds);
        assert_eq!(cheaper.recheck_provider.as_deref(), Some("Vast.ai"));
        assert_eq!(cheaper.price_delta_usd, Some(-0.5));

        // No current comparable quote -> not holding, nulls, never invented.
        let none = evaluate_recheck(&snap, None);
        assert!(!none.still_holds);
        assert_eq!(none.recheck_provider, None);
        assert_eq!(none.recheck_price_per_hour_usd, None);
        assert_eq!(none.price_delta_usd, None);
    }

    #[test]
    fn hash_chain_verifies_and_detects_tamper() {
        let mut entries = Vec::new();
        let snap = append_snapshot(
            &mut entries,
            "H100",
            "SXM",
            "on-demand",
            168,
            &quote("RunPod Secure", 2.5),
            "2026-12-24T12:00:00Z".to_string(),
        )
        .unwrap();
        let outcome = evaluate_recheck(&snap, Some(&quote("RunPod Secure", 2.5)));
        let recheck = append_recheck(
            &mut entries,
            &snap,
            &outcome,
            "2026-12-24T13:00:00Z".to_string(),
        )
        .unwrap();
        assert_eq!(recheck.prev_hash, snap.hash);
        assert_eq!(recheck.kind, "recheck");
        assert_eq!(recheck.snapshot_id.as_deref(), Some(snap.id.as_str()));
        assert_eq!(recheck.still_holds, Some(true));
        assert!(verify_chain(&entries));

        // Tamper a quoted price.
        let mut tampered = entries.clone();
        tampered[0].price_per_hour_usd = Some(0.01);
        assert!(!verify_chain(&tampered));

        // Tamper a recheck outcome.
        let mut tampered2 = entries.clone();
        tampered2[1].still_holds = Some(false);
        assert!(!verify_chain(&tampered2));

        // Break prevHash linkage.
        let mut tampered3 = entries.clone();
        tampered3[1].prev_hash = GENESIS_PREV_HASH.to_string();
        assert!(!verify_chain(&tampered3));

        // Truncated chain is still internally valid, but a dropped entry is
        // detectable against the original tip hash.
        assert!(verify_chain(&entries[..1]));
        assert_ne!(entries[..1][0].hash, entries[1].hash);
    }

    #[test]
    fn summary_empty_state_is_honest_and_counts_only_real_records() {
        let empty = summary_json(&[], 3600);
        assert_eq!(empty["snapshotCount"], 0);
        assert_eq!(empty["recheckCount"], 0);
        assert!(empty["accuracy"].is_null());
        assert!(empty["accuracyPct"].is_null());
        assert!(empty["historyBeginsAt"].is_null());
        assert_eq!(empty["chainValid"], true);
        assert!(empty["records"].as_array().unwrap().is_empty());

        let mut entries = Vec::new();
        let snap = append_snapshot(
            &mut entries,
            "H100",
            "SXM",
            "on-demand",
            168,
            &quote("RunPod Secure", 2.5),
            "2026-12-24T12:00:00Z".to_string(),
        )
        .unwrap();
        // Snapshot only: accuracy is still null (no recheck yet).
        let only_snap = summary_json(&entries, 3600);
        assert_eq!(only_snap["snapshotCount"], 1);
        assert_eq!(only_snap["recheckCount"], 0);
        assert!(only_snap["accuracy"].is_null());

        // One holding recheck, one failing recheck -> accuracy 0.5.
        let hold = evaluate_recheck(&snap, Some(&quote("RunPod Secure", 2.5)));
        append_recheck(&mut entries, &snap, &hold, "2026-12-24T13:00:00Z".to_string()).unwrap();
        let snap2 = append_snapshot(
            &mut entries,
            "H100",
            "SXM",
            "on-demand",
            168,
            &quote("Vast.ai", 2.0),
            "2026-12-24T14:00:00Z".to_string(),
        )
        .unwrap();
        let miss = evaluate_recheck(&snap2, Some(&quote("Vast.ai", 2.5)));
        append_recheck(&mut entries, &snap2, &miss, "2026-12-24T15:00:00Z".to_string()).unwrap();
        let summary = summary_json(&entries, 3600);
        assert_eq!(summary["snapshotCount"], 2);
        assert_eq!(summary["recheckCount"], 2);
        assert_eq!(summary["holdsCount"], 1);
        assert_eq!(summary["accuracy"], 0.5);
        assert_eq!(summary["accuracyPct"], 50.0);
        assert_eq!(summary["historyBeginsAt"], "2026-12-24T12:00:00Z");
        assert_eq!(summary["chainValid"], true);
    }

    #[tokio::test]
    async fn store_persists_and_rechecks_once() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rackcite-verdict-accuracy-test-{}-{nanos}",
            std::process::id()
        ));
        let store = VerdictAccuracyStore::new(dir.join("verdict-accuracy.json"));
        let now = 1_800_000_000;
        let q = quote("RunPod Secure", 2.5);
        assert!(store
            .record_snapshot_if_due("H100", "SXM", "on-demand", 168, &q, now, 3600)
            .await
            .unwrap()
            .is_some());
        // Same interval: no duplicate snapshot.
        assert!(store
            .record_snapshot_if_due("H100", "SXM", "on-demand", 168, &q, now + 10, 3600)
            .await
            .unwrap()
            .is_none());
        let entries = store.list().await.unwrap();
        let snap_id = entries[0].id.clone();
        let recheck = store
            .record_recheck(&snap_id, Some(&quote("Vast.ai", 2.4)), now + 3600)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(recheck.still_holds, Some(false));
        // Recheck is recorded once per snapshot.
        assert!(store
            .record_recheck(&snap_id, Some(&quote("Vast.ai", 2.4)), now + 3700)
            .await
            .unwrap()
            .is_none());
        let entries = store.list().await.unwrap();
        assert_eq!(entries.len(), 2);
        assert!(verify_chain(&entries));
        assert_eq!(pending_snapshots(&entries).len(), 0);
        assert!(should_snapshot(&entries, "H100", "SXM", "on-demand", 168, now + 3600, 3600));
        assert!(!should_snapshot(&entries, "H100", "SXM", "on-demand", 168, now + 3599, 3600));
    }

    const LEGACY_VERDICT_FIXTURE: &str = r#"[
{"id":"a249650f-17bf-4cb7-90ad-e8f735c60e45","kind":"snapshot","recordedAt":"2026-12-24T18:38:19Z","gpu":"H100","variant":"SXM","billing":"on-demand","hours":168,"provider":"Vast.ai","pricePerHourUsd":2.34,"totalUsd":392.37,"checkedAt":"2026-12-24T18:38:19Z","sourceType":"live-api","freshness":{"ageSeconds":0,"checkedAt":"2026-12-24T18:38:19Z","checkedDate":"2026-12-24","sourceType":"live-api","status":"fresh","thresholdSeconds":3600},"snapshotId":null,"stillHolds":null,"recheckProvider":null,"recheckPricePerHourUsd":null,"priceDeltaUsd":null,"prevHash":"0000000000000000000000000000000000000000000000000000000000000000","hash":"7243e7c05222e226be657e171371a3b3117f523ca2817c214218d877bbe85032"},
{"id":"70ee0c71-adff-439e-8145-79247804a111","kind":"recheck","recordedAt":"2026-12-24T18:49:15Z","gpu":"H100","variant":"SXM","billing":"on-demand","hours":168,"provider":"Vast.ai","pricePerHourUsd":2.34,"totalUsd":392.37,"checkedAt":"2026-12-24T18:38:19Z","sourceType":"live-api","freshness":{"ageSeconds":0,"checkedAt":"2026-12-24T18:38:19Z","checkedDate":"2026-12-24","sourceType":"live-api","status":"fresh","thresholdSeconds":3600},"snapshotId":"a249650f-17bf-4cb7-90ad-e8f735c60e45","stillHolds":true,"recheckProvider":"Vast.ai","recheckPricePerHourUsd":2.34,"priceDeltaUsd":0.0,"prevHash":"7243e7c05222e226be657e171371a3b3117f523ca2817c214218d877bbe85032","hash":"50b21079fd9231b447efd19598b8916e799254313d2d97a90fad182fc314ef95"},
{"id":"b163e8d2-16ca-49b2-a792-7e9967e9d3f6","kind":"snapshot","recordedAt":"2026-12-24T19:42:08Z","gpu":"H100","variant":"SXM","billing":"on-demand","hours":168,"provider":"RunPod Community","pricePerHourUsd":2.69,"totalUsd":451.92,"checkedAt":"2026-12-24T19:42:07Z","sourceType":"live-api","freshness":{"ageSeconds":1,"checkedAt":"2026-12-24T19:42:07Z","checkedDate":"2026-12-24","sourceType":"live-api","status":"fresh","thresholdSeconds":3600},"snapshotId":null,"stillHolds":null,"recheckProvider":null,"recheckPricePerHourUsd":null,"priceDeltaUsd":null,"prevHash":"50b21079fd9231b447efd19598b8916e799254313d2d97a90fad182fc314ef95","hash":"0d5c8cb6b6ee8b71dece4c669f902019bb03662494f74f97b7e5fa7a8927a994"},
{"id":"8fcb7ab8-f034-42ae-bef7-db09a6c21c17","kind":"recheck","recordedAt":"2026-12-24T19:43:48Z","gpu":"H100","variant":"SXM","billing":"on-demand","hours":168,"provider":"RunPod Community","pricePerHourUsd":2.69,"totalUsd":451.92,"checkedAt":"2026-12-24T19:42:07Z","sourceType":"live-api","freshness":{"ageSeconds":1,"checkedAt":"2026-12-24T19:42:07Z","checkedDate":"2026-12-24","sourceType":"live-api","status":"fresh","thresholdSeconds":3600},"snapshotId":"b163e8d2-16ca-49b2-a792-7e9967e9d3f6","stillHolds":true,"recheckProvider":"RunPod Community","recheckPricePerHourUsd":2.69,"priceDeltaUsd":0.0,"prevHash":"0d5c8cb6b6ee8b71dece4c669f902019bb03662494f74f97b7e5fa7a8927a994","hash":"2a1ac17bd318a8a04a94c1021f7124949cd326ebd73aca552a8d185ecb2f60e4"}
]"#;

    #[test]
    fn scope_is_catalog_derived_and_covers_all_50_variants() {
        let pairs = scope_pairs();
        let expected: Vec<(String, String)> = crate::catalog::CATALOG
            .iter()
            .map(|v| (v.gpu.to_string(), v.variant.to_string()))
            .collect();
        assert_eq!(pairs, expected);
        assert_eq!(pairs.len(), 50);
    }

    #[test]
    fn legacy_single_variant_fixture_summarizes_identically_and_stays_valid() {
        let entries: Vec<VerdictRecord> = serde_json::from_str(LEGACY_VERDICT_FIXTURE).unwrap();
        assert_eq!(entries.len(), 4);
        assert!(verify_chain(&entries));
        let summary = summary_json(&entries, 3600);
        // Existing fields keep their exact legacy semantics.
        assert_eq!(summary["snapshotCount"], 2);
        assert_eq!(summary["recheckCount"], 2);
        assert_eq!(summary["holdsCount"], 2);
        assert_eq!(summary["accuracy"], 1.0);
        assert_eq!(summary["accuracyPct"], 100.0);
        assert_eq!(summary["historyBeginsAt"], "2026-12-24T18:38:19Z");
        assert_eq!(summary["chainValid"], true);
        assert_eq!(summary["pendingSnapshotCount"], 0);
        assert_eq!(summary["resolvedSnapshotCount"], 2);
        // Additive scope: legacy history is H100-only, so first full scope is null.
        assert!(summary["scope"]["firstFullScopeAt"].is_null());
        assert_eq!(summary["scope"]["scopeVariantCount"], 50);
        assert_eq!(summary["scope"]["catalogVariantCount"], 50);
        assert_eq!(summary["scope"]["variantsWithSnapshots"], 1);
        // Per-variant and per-provider math derived from the fixture.
        let h100 = summary["byVariant"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["gpu"] == "H100" && v["variant"] == "SXM")
            .unwrap();
        assert_eq!(h100["snapshotCount"], 2);
        assert_eq!(h100["recheckCount"], 2);
        assert_eq!(h100["holdsCount"], 2);
        assert_eq!(h100["accuracyPct"], 100.0);
        assert_eq!(h100["smallSample"], true);
        let vast = summary["byProvider"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["provider"] == "Vast.ai")
            .unwrap();
        assert_eq!(vast["quotedSnapshotCount"], 1);
        assert_eq!(vast["resolvedCount"], 1);
        assert_eq!(vast["holdsCount"], 1);
        assert_eq!(vast["accuracyPct"], 100.0);
        assert_eq!(vast["smallSample"], true);
        let lambda = summary["byProvider"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["provider"] == "Lambda")
            .unwrap();
        assert_eq!(lambda["resolvedCount"], 0);
        assert!(lambda["accuracy"].is_null());
        assert_eq!(lambda["insufficientSample"], true);
    }

    #[tokio::test]
    async fn batch_cycle_snapshots_multi_variant_and_resolves_pending() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rackcite-verdict-cycle-test-{}-{nanos}",
            std::process::id()
        ));
        let store = VerdictAccuracyStore::new(dir.join("verdict-accuracy.json"));
        let pairs = vec![
            ("H100".to_string(), "SXM".to_string()),
            ("L40".to_string(), "standard".to_string()),
            ("GH200".to_string(), "standard".to_string()), // no quote -> absent
        ];
        let now = 1_800_000_000;
        let current = vec![
            ("H100".to_string(), "SXM".to_string(), quote("RunPod Community", 2.5)),
            ("L40".to_string(), "standard".to_string(), quote("Hyperstack", 1.0)),
        ];
        let appended = store
            .record_cycle(&pairs, "on-demand", 168, &current, now, 3600)
            .await
            .unwrap();
        assert_eq!(appended, 2, "two variants with quotes, absent GH200 skipped");
        let entries = store.list().await.unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.kind == "snapshot"));
        assert!(entries.iter().any(|e| e.gpu == "L40" && e.provider.as_deref() == Some("Hyperstack")));
        assert!(!entries.iter().any(|e| e.gpu == "GH200"), "absent variant must not be invented");
        // Too soon for new snapshots, but pending snapshots resolve against the
        // current cheapest: H100 holds, L40 changed provider/price.
        let current2 = vec![
            ("H100".to_string(), "SXM".to_string(), quote("RunPod Community", 2.5)),
            ("L40".to_string(), "standard".to_string(), quote("RunPod Community", 0.9)),
        ];
        let appended = store
            .record_cycle(&pairs, "on-demand", 168, &current2, now + 60, 3600)
            .await
            .unwrap();
        assert_eq!(appended, 2, "two pending snapshots resolved, no new snapshots due");
        // After the interval: no pending left, two fresh snapshots recorded.
        let appended = store
            .record_cycle(&pairs, "on-demand", 168, &current2, now + 3600, 3600)
            .await
            .unwrap();
        assert_eq!(appended, 2, "2 new snapshots after interval");
        let entries = store.list().await.unwrap();
        assert_eq!(entries.len(), 6);
        assert!(verify_chain(&entries));
        let summary = summary_json(&entries, 3600);
        assert_eq!(summary["snapshotCount"], 4);
        assert_eq!(summary["recheckCount"], 2);
        assert_eq!(summary["holdsCount"], 1);
        assert_eq!(summary["accuracy"], 0.5);
        assert_eq!(summary["pendingSnapshotCount"], 2);
        assert_eq!(summary["resolvedSnapshotCount"], 2);
        assert_eq!(summary["scope"]["firstFullScopeAt"], "2027-01-15T08:00:00Z");
        assert_eq!(summary["scope"]["variantsWithSnapshots"], 2);
        let h100 = summary["byVariant"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["gpu"] == "H100")
            .unwrap();
        assert_eq!(h100["snapshotCount"], 2);
        assert_eq!(h100["recheckCount"], 1);
        assert_eq!(h100["holdsCount"], 1);
        assert_eq!(h100["accuracyPct"], 100.0);
        assert_eq!(h100["pendingCount"], 1);
        let l40 = summary["byVariant"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["gpu"] == "L40")
            .unwrap();
        assert_eq!(l40["snapshotCount"], 2);
        assert_eq!(l40["recheckCount"], 1);
        assert_eq!(l40["holdsCount"], 0);
        assert_eq!(l40["accuracyPct"], 0.0);
        assert_eq!(l40["pendingCount"], 1);
        let gh200 = summary["byVariant"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["gpu"] == "GH200")
            .unwrap();
        assert_eq!(gh200["snapshotCount"], 0);
        assert!(gh200["accuracy"].is_null());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cheapest_from_comparison_reads_first_quote_and_freshness() {
        let comparison = json!({
            "quotes": [{
                "provider": "Alpha",
                "pricePerHourUsd": 2.5,
                "totalUsd": 420.0,
                "checkedAt": "2026-12-24T12:00:00Z",
                "sourceType": "live-api",
                "freshness": {"status": "fresh", "ageSeconds": 60, "thresholdSeconds": 3600, "sourceType": "live-api"}
            }]
        });
        let q = cheapest_from_comparison(&comparison).unwrap();
        assert_eq!(q.provider, "Alpha");
        assert_eq!(q.price_per_hour_usd, 2.5);
        assert_eq!(q.freshness["status"], "fresh");
        assert!(cheapest_from_comparison(&json!({"quotes": []})).is_none());
    }
}
