use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::catalog::{self, GpuVariant};

#[cfg(test)]
pub static LIVE_RUNPOD_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub static LIVE_VAST_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub fn reset_live_call_counters() {
    LIVE_RUNPOD_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
    LIVE_VAST_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
pub fn live_runpod_calls() -> usize {
    LIVE_RUNPOD_CALLS.load(std::sync::atomic::Ordering::SeqCst)
}

#[cfg(test)]
pub fn live_vast_calls() -> usize {
    LIVE_VAST_CALLS.load(std::sync::atomic::Ordering::SeqCst)
}

const RUNPOD_GRAPHQL_URL: &str = "https://api.runpod.io/graphql";
const RUNPOD_SOURCE_URL: &str = "https://www.runpod.io/pricing";
const VAST_BUNDLES_URL: &str = "https://console.vast.ai/api/v0/bundles/";
const VAST_SOURCE_URL: &str = "https://vast.ai/pricing";
const LIVE_TIMEOUT_SECS: u64 = 5;
const CURATED_JSON: &str = include_str!("../data/quotes.json");
const CURATED_CHECKED_DATE: &str = "2026-12-24";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteRow {
    pub provider: String,
    pub gpu: String,
    pub variant: String,
    pub billing: String,
    pub price_per_hour_usd: f64,
    pub source_url: String,
    pub checked_at: String,
    #[serde(default = "default_source_type")]
    pub source_type: String,
    #[serde(default)]
    pub source_passage: String,
    #[serde(default)]
    pub source_passage_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

fn default_source_type() -> String {
    "curated".to_string()
}

/// Freshness SLA thresholds.
/// - live-api rows older than 60 minutes are stale and excluded from ranking/verdict.
/// - curated rows older than 7 days are labelled curated with their checked date;
///   curated rows older than 30 days are excluded entirely.
pub const LIVE_ROW_MAX_AGE_SECS: i64 = 3_600;
pub const CURATED_LABEL_THRESHOLD_SECS: i64 = 7 * 86_400;
pub const CURATED_MAX_AGE_SECS: i64 = 30 * 86_400;
const UNPARSEABLE_AGE_SECS: i64 = 9_999_999_999;

fn is_live_source_type(source_type: &str) -> bool {
    source_type.eq_ignore_ascii_case("live-api")
        || source_type.eq_ignore_ascii_case("gateway-evidence")
}

fn checked_age_seconds(checked_at: &str, now_unix: i64) -> i64 {
    match crate::fixing::rfc3339_to_unix(checked_at) {
        Some(ts) => (now_unix - ts).max(0),
        None => UNPARSEABLE_AGE_SECS,
    }
}

/// Freshness object for a quote row:
/// `{status, ageSeconds, thresholdSeconds, sourceType, checkedAt, checkedDate}`
/// - sourceType: `live-api` for stored `live-api`/`gateway-evidence` rows, else `curated`.
/// - live-api: status `fresh` when ageSeconds <= 3600, otherwise `stale` (excluded).
/// - curated: status `curated`; thresholdSeconds is the 7-day label threshold
///   (rows older than that are still labelled curated with checkedDate);
///   `maxAgeSeconds` is the 30-day exclusion limit.
pub fn row_freshness(row: &QuoteRow, now_unix: i64) -> Value {
    let live = is_live_source_type(&row.source_type);
    let source_type = if live { "live-api" } else { "curated" };
    let age = checked_age_seconds(&row.checked_at, now_unix);
    let (status, threshold) = if live {
        (
            if age <= LIVE_ROW_MAX_AGE_SECS {
                "fresh"
            } else {
                "stale"
            },
            LIVE_ROW_MAX_AGE_SECS,
        )
    } else {
        ("curated", CURATED_LABEL_THRESHOLD_SECS)
    };
    let checked_date = row.checked_at.get(..10).unwrap_or(&row.checked_at);
    let mut obj = json!({
        "status": status,
        "ageSeconds": age,
        "thresholdSeconds": threshold,
        "sourceType": source_type,
        "checkedAt": row.checked_at,
        "checkedDate": checked_date,
    });
    if !live {
        obj["maxAgeSeconds"] = json!(CURATED_MAX_AGE_SECS);
    }
    obj
}

/// Returns the exclusion reason when a row violates the freshness SLA.
pub fn freshness_exclusion_reason(row: &QuoteRow, now_unix: i64) -> Option<String> {
    let live = is_live_source_type(&row.source_type);
    let age = checked_age_seconds(&row.checked_at, now_unix);
    if live && age > LIVE_ROW_MAX_AGE_SECS {
        return Some(format!(
            "live-api row stale: age {age}s exceeds {LIVE_ROW_MAX_AGE_SECS}s threshold (checkedAt {})",
            row.checked_at
        ));
    }
    if !live && age > CURATED_MAX_AGE_SECS {
        return Some(format!(
            "curated row older than 30 days: age {age}s exceeds {CURATED_MAX_AGE_SECS}s maximum (checkedAt {})",
            row.checked_at
        ));
    }
    None
}

/// True when a comparison contains at least one fresh live-api row in its ranking.
pub fn comparison_has_fresh_live_row(comparison: &Value) -> bool {
    comparison
        .get("quotes")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter().any(|row| {
                row.pointer("/freshness/sourceType").and_then(Value::as_str) == Some("live-api")
                    && row.pointer("/freshness/status").and_then(Value::as_str) == Some("fresh")
            })
        })
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
struct CuratedFile {
    quotes: Vec<QuoteRow>,
}

struct ScoredQuote {
    provider: String,
    gpu: String,
    variant: String,
    billing: String,
    price_cents: i64,
    total_cents: i64,
    source_url: String,
    checked_at: String,
    source_type: String,
    source_passage: String,
    source_passage_kind: String,
    evidence_id: Option<String>,
    request_id: Option<String>,
    freshness: Value,
}

/// Overlay refreshed/live rows over curated rows by (provider, gpu, variant, billing),
/// case-insensitive. Existing curated order is preserved for replacements; unmatched
/// refreshed rows are appended.
pub fn overlay_rows(curated: &[QuoteRow], refreshed: &[QuoteRow]) -> Vec<QuoteRow> {
    let mut out = curated.to_vec();
    for fresh in refreshed {
        let existing = out.iter_mut().find(|row| {
            row.provider.eq_ignore_ascii_case(&fresh.provider)
                && row.gpu.eq_ignore_ascii_case(&fresh.gpu)
                && row.variant.eq_ignore_ascii_case(&fresh.variant)
                && row.billing.eq_ignore_ascii_case(&fresh.billing)
        });
        match existing {
            Some(slot) => *slot = fresh.clone(),
            None => out.push(fresh.clone()),
        }
    }
    out
}

/// Effective source passage and its kind. When `source_passage` is empty we
/// synthesize a clearly labeled deterministic snapshot description so callers
/// never mistake generated text for a verbatim provider quote.
fn effective_passage(row: &QuoteRow) -> (String, String) {
    if row.source_passage.is_empty() {
        (
            format!(
                "{} {} {} {}: ${:.2} per GPU-hour (checked {}, source {})",
                row.provider,
                row.gpu,
                row.variant,
                row.billing,
                row.price_per_hour_usd,
                row.checked_at,
                row.source_url
            ),
            "curated-snapshot".to_string(),
        )
    } else {
        let kind = if row.source_passage_kind.is_empty() {
            "curated-snapshot".to_string()
        } else {
            row.source_passage_kind.clone()
        };
        (row.source_passage.clone(), kind)
    }
}

/// Canonical snapshot string (UTF-8, `|`-separated in exact order):
/// `provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage`
/// where `priceCents` is the rounded integer cents (`(price * 100.0).round() as i64`).
/// `snapshotHash` is the lowercase hex SHA-256 digest of these exact bytes.
#[allow(clippy::too_many_arguments)]
pub fn canonical_snapshot_string(
    provider: &str,
    gpu: &str,
    variant: &str,
    billing: &str,
    price_cents: i64,
    source_url: &str,
    checked_at: &str,
    source_type: &str,
    source_passage_kind: &str,
    source_passage: &str,
) -> String {
    format!(
        "{provider}|{gpu}|{variant}|{billing}|{price_cents}|{source_url}|{checked_at}|{source_type}|{source_passage_kind}|{source_passage}"
    )
}

#[allow(clippy::too_many_arguments)]
pub fn snapshot_hash(
    provider: &str,
    gpu: &str,
    variant: &str,
    billing: &str,
    price_cents: i64,
    source_url: &str,
    checked_at: &str,
    source_type: &str,
    source_passage_kind: &str,
    source_passage: &str,
) -> String {
    let canonical = canonical_snapshot_string(
        provider,
        gpu,
        variant,
        billing,
        price_cents,
        source_url,
        checked_at,
        source_type,
        source_passage_kind,
        source_passage,
    );
    let digest = Sha256::digest(canonical.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Entry point required by the backend contract.
pub async fn compare_quotes(gpu: &str, hours: u64, variant: &str, billing: &str) -> Value {
    let mut notes = Vec::new();

    let mut candidates = match load_curated_rows() {
        Ok(rows) => rows,
        Err(err) => {
            notes.push(format!(
                "Could not load curated snapshot data/quotes.json: {err}."
            ));
            Vec::new()
        }
    };

    let refreshed_rows = crate::gateway::SnapshotStore::from_env()
        .load()
        .await
        .rows;
    if !refreshed_rows.is_empty() {
        let mut summary = Vec::new();
        for r in &refreshed_rows {
            match &r.evidence_id {
                Some(ev) => summary.push(format!(
                    "{} {} {} (${:.2}/h, evidence {ev}, checked {})",
                    r.provider, r.variant, r.billing, r.price_per_hour_usd, r.checked_at
                )),
                None => summary.push(format!(
                    "{} {} {} (${:.2}/h, no evidence id, checked {})",
                    r.provider, r.variant, r.billing, r.price_per_hour_usd, r.checked_at
                )),
            }
        }
        candidates = overlay_rows(&candidates, &refreshed_rows);
        notes.push(format!(
            "Research-gateway refreshed rows (sourceType gateway-evidence) overlaid where provider/gpu/variant/billing match: {}. Unrefreshed rows remain curated.",
            summary.join("; ")
        ));
    }

    let entry = catalog::lookup_variant(gpu, variant);
    if let Some(entry) = entry {
        if entry.runpod_id.is_some() || entry.vast_name.is_some() {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(LIVE_TIMEOUT_SECS))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());

            if entry.runpod_id.is_some() {
                match fetch_live_runpod(&client, entry).await {
                    Ok(live_rows) if !live_rows.is_empty() => {
                        let live_checked_at = live_rows[0].checked_at.clone();
                        let mut live_providers: Vec<&str> = Vec::new();
                        for row in &live_rows {
                            if !live_providers.contains(&row.provider.as_str()) {
                                live_providers.push(row.provider.as_str());
                            }
                        }
                        // Replace only matching provider+gpu+variant+billing rows; live
                        // tiers that are absent (cloud flag false) leave other tiers intact.
                        candidates = overlay_rows(&candidates, &live_rows);
                        notes.push(format!(
                            "Live from RunPod public GraphQL API (checked {live_checked_at}, secureCloud/communityCloud gated): {}; any unreturned RunPod tier or non-RunPod provider comes from gateway-refreshed rows (where present) or curated snapshots checked {CURATED_CHECKED_DATE}.",
                            live_providers.join(", ")
                        ));
                    }
                    Ok(_) => {
                        notes.push(format!(
                            "RunPod live API returned no cloud-enabled positive price for {gpu} {variant}; kept gateway-refreshed or curated RunPod rows where present (checked {CURATED_CHECKED_DATE})."
                        ));
                    }
                    Err(err) => {
                        notes.push(format!(
                            "Live RunPod fetch failed ({err}); fell back to gateway-refreshed rows (where present) or curated RunPod snapshot in data/quotes.json (checked {CURATED_CHECKED_DATE}, sourceType curated)."
                        ));
                    }
                }
            } else {
                notes.push(format!(
                    "No RunPod live mapping for {gpu} {variant}; RunPod rows (if any) are curated snapshot only (checked {CURATED_CHECKED_DATE})."
                ));
            }

            if entry.vast_name.is_some() {
                match fetch_live_vast(&client, entry, hours).await {
                    Ok(Some(row)) => {
                        notes.push(format!(
                            "Live from Vast.ai bundles API (checked {}): cheapest verified 1x GPU listing passing the memory (gpu_ram) filter at ${:.4}/h; this is a specific marketplace host listing (host varies), not a typical market rate. Replaces Vast.ai rows only for matching provider+gpu+variant+billing.",
                            row.checked_at, row.price_per_hour_usd
                        ));
                        candidates = overlay_rows(&candidates, std::slice::from_ref(&row));
                    }
                    Ok(None) => {
                        notes.push(format!(
                            "Live Vast.ai lookup found no verified 1x GPU listing within the RAM tolerance for {gpu} {variant}; kept gateway-refreshed or curated Vast.ai rows where present."
                        ));
                    }
                    Err(err) => {
                        notes.push(format!(
                            "Live Vast.ai fetch failed ({err}); fell back to gateway-refreshed rows (where present) or curated Vast.ai snapshot (checked {CURATED_CHECKED_DATE})."
                        ));
                    }
                }
            } else {
                notes.push(format!(
                    "No Vast.ai live mapping for {gpu} {variant}; Vast.ai rows (if any) come from gateway refresh or curated snapshot only."
                ));
            }
        }

        if entry.runpod_id.is_none() && entry.vast_name.is_none() {
            notes.push(format!(
                "Curated-only for {gpu} {variant}: no live RunPod or Vast.ai mapping exists for this variant; quotes come from curated Lambda/Hyperstack/Shadeform snapshots (or other sourced rows above), never invented prices."
            ));
        }
    } else {
        notes.push(format!(
            "{gpu} {variant} is not in the GPU catalog; using curated snapshot rows only."
        ));
    }

    notes.push(format!(
        "Curated rows are point-in-time snapshots checked {CURATED_CHECKED_DATE} (Lambda 1x GPU rows checked 2026-12-24T13:50:00Z; Hyperstack 1x on-demand per-GPU rows checked 2026-12-24T20:06:59Z; Shadeform marketplace 1x on-demand rows checked 2026-12-24T20:07:07Z), not live quotes; confirm current rates and availability on each sourceUrl before renting."
    ));
    notes.push(format!(
        "Freshness SLA: live-api rows older than {} minutes are stale and excluded from ranking/verdict; curated rows are labelled curated with their checked date and excluded entirely after {} days.",
        LIVE_ROW_MAX_AGE_SECS / 60,
        CURATED_MAX_AGE_SECS / 86_400
    ));
    notes.push(
        "Marketplace pricing (RunPod Community, Vast.ai, Shadeform) varies by host/cloud, location, uptime/reliability and supply. Live Vast.ai rows are the cheapest verified 1x GPU listing matching the RAM filter at check time; gateway-refreshed Vast.ai rows are Aliteq typical rates; curated Vast.ai rows are point-in-time snapshots. Lambda rows are curated snapshots (or gateway H100 evidence). Hyperstack rows are curated direct-provider 1x on-demand per-GPU prices from provider pages. Shadeform rows are curated marketplace 1x on-demand instance-type prices (hourly_price in cents/hr from the public API, reflecting the underlying cloud's price); they are comparable-only exact variant mappings and never divide multi-GPU node prices. Totals cover GPU time only and exclude storage, network egress and taxes."
            .to_string(),
    );

    // Evaluate freshness after provider requests finish so ranking uses the
    // current time, not the request start time.
    let generated_at = now_rfc3339();
    build_comparison(
        gpu,
        hours,
        variant,
        billing,
        candidates,
        notes,
        &generated_at,
    )
}

/// Pure filtering, sorting and money math (no network or clock access).
pub fn build_comparison(
    gpu: &str,
    hours: u64,
    variant: &str,
    billing: &str,
    candidates: Vec<QuoteRow>,
    mut notes: Vec<String>,
    generated_at: &str,
) -> Value {
    let mut comparable: Vec<ScoredQuote> = Vec::new();
    let mut rejected_quotes: Vec<Value> = Vec::new();
    let mut skipped_other_gpu = 0usize;
    let now_unix = crate::fixing::rfc3339_to_unix(generated_at).unwrap_or(0);

    for row in candidates {
        let gpu_matches = row.gpu.eq_ignore_ascii_case(gpu);
        if !gpu_matches {
            skipped_other_gpu += 1;
            continue;
        }

        let freshness = row_freshness(&row, now_unix);
        let mut reasons = Vec::new();
        if !row.variant.eq_ignore_ascii_case(variant) {
            reasons.push(format!("variant {} != {}", row.variant, variant));
        }
        if !row.billing.eq_ignore_ascii_case(billing) {
            reasons.push(format!("billing {} != {}", row.billing, billing));
        }
        if !row.price_per_hour_usd.is_finite() || row.price_per_hour_usd <= 0.0 {
            reasons.push(format!("invalid price {}", row.price_per_hour_usd));
        }
        if let Some(reason) = freshness_exclusion_reason(&row, now_unix) {
            reasons.push(reason);
        }

        let price_cents = (row.price_per_hour_usd * 100.0).round() as i64;
        let total_cents = (row.price_per_hour_usd * hours as f64 * 100.0).round() as i64;
        let (source_passage, source_passage_kind) = effective_passage(&row);

        if !reasons.is_empty() {
            notes.push(format!(
                "Rejected {} ({} {} {}, ${:.2}/h, sourceType {}): {}.",
                row.provider,
                row.gpu,
                row.variant,
                row.billing,
                row.price_per_hour_usd,
                row.source_type,
                reasons.join("; ")
            ));
            let hash = snapshot_hash(
                &row.provider,
                &row.gpu,
                &row.variant,
                &row.billing,
                price_cents,
                &row.source_url,
                &row.checked_at,
                &row.source_type,
                &source_passage_kind,
                &source_passage,
            );
            let mut obj = json!({
                "provider": row.provider,
                "gpu": row.gpu,
                "variant": row.variant,
                "billing": row.billing,
                "pricePerHourUsd": price_cents as f64 / 100.0,
                "totalUsd": total_cents as f64 / 100.0,
                "sourceUrl": row.source_url,
                "checkedAt": row.checked_at,
                "sourceType": row.source_type,
                "sourcePassage": source_passage,
                "sourcePassageKind": source_passage_kind,
                "snapshotHash": hash,
                "snapshotHashAlgorithm": "sha256",
                "comparable": false,
                "rejectionReasons": reasons,
                "freshness": freshness,
            });
            if let Some(ev) = row.evidence_id {
                obj["evidenceId"] = json!(ev);
            }
            if let Some(rid) = row.request_id {
                obj["requestId"] = json!(rid);
            }
            rejected_quotes.push(obj);
            continue;
        }

        comparable.push(ScoredQuote {
            provider: row.provider,
            gpu: row.gpu,
            variant: row.variant,
            billing: row.billing,
            price_cents,
            total_cents,
            source_url: row.source_url,
            checked_at: row.checked_at,
            source_type: row.source_type,
            source_passage,
            source_passage_kind,
            evidence_id: row.evidence_id,
            request_id: row.request_id,
            freshness,
        });
    }

    if skipped_other_gpu > 0 {
        notes.push(format!(
            "Ignored {skipped_other_gpu} quote row(s) for other GPU models (only {gpu} requested)."
        ));
    }

    comparable.sort_by(|a, b| {
        a.total_cents
            .cmp(&b.total_cents)
            .then_with(|| a.price_cents.cmp(&b.price_cents))
            .then_with(|| a.provider.cmp(&b.provider))
    });

    let cheapest_provider: Value = comparable
        .first()
        .map(|q| Value::String(q.provider.clone()))
        .unwrap_or(Value::Null);
    let cheapest_freshness: Value = comparable
        .first()
        .map(|q| q.freshness.clone())
        .unwrap_or(Value::Null);
    let fresh_live_row_count = comparable
        .iter()
        .filter(|q| {
            q.freshness["sourceType"] == "live-api" && q.freshness["status"] == "fresh"
        })
        .count();

    let savings_usd = if let (Some(first), Some(last)) = (comparable.first(), comparable.last()) {
        (last.total_cents - first.total_cents) as f64 / 100.0
    } else {
        notes.push(format!(
            "No comparable quotes found for {gpu} {variant} {billing}; cheapestProvider is null and quotes is empty."
        ));
        0.0
    };

    let quotes: Vec<Value> = comparable
        .into_iter()
        .map(|q| {
            let hash = snapshot_hash(
                &q.provider,
                &q.gpu,
                &q.variant,
                &q.billing,
                q.price_cents,
                &q.source_url,
                &q.checked_at,
                &q.source_type,
                &q.source_passage_kind,
                &q.source_passage,
            );
            let mut obj = json!({
                "provider": q.provider,
                "gpu": q.gpu,
                "variant": q.variant,
                "billing": q.billing,
                "pricePerHourUsd": q.price_cents as f64 / 100.0,
                "totalUsd": q.total_cents as f64 / 100.0,
                "sourceUrl": q.source_url,
                "checkedAt": q.checked_at,
                "sourceType": q.source_type,
                "sourcePassage": q.source_passage,
                "sourcePassageKind": q.source_passage_kind,
                "snapshotHash": hash,
                "snapshotHashAlgorithm": "sha256",
                "comparable": true,
                "freshness": q.freshness,
            });
            if let Some(ev) = q.evidence_id {
                obj["evidenceId"] = json!(ev);
            }
            if let Some(rid) = q.request_id {
                obj["requestId"] = json!(rid);
            }
            obj
        })
        .collect();

    json!({
        "gpu": gpu,
        "hours": hours,
        "variant": variant,
        "billing": billing,
        "generatedAt": generated_at,
        "quotes": quotes,
        "rejectedQuotes": rejected_quotes,
        "cheapestProvider": cheapest_provider,
        "savingsVsMostExpensiveUsd": savings_usd,
        "freshness": cheapest_freshness,
        "freshLiveRowCount": fresh_live_row_count,
        "notes": notes,
    })
}

/// Fixed, deterministic free example for `GET /api/replay` (no clock, no network).
pub fn replay_example() -> Value {
    let checked_at = "2026-12-24T00:00:00Z";
    let hyperstack_url = "https://www.hyperstack.cloud/nvidia-h100-sxm";
    let candidates = vec![
        QuoteRow {
            provider: "Hyperstack".to_string(),
            gpu: "H100".to_string(),
            variant: "SXM".to_string(),
            billing: "on-demand".to_string(),
            price_per_hour_usd: 3.84,
            source_url: hyperstack_url.to_string(),
            checked_at: checked_at.to_string(),
            source_type: "curated".to_string(),
            source_passage: "NVIDIA H100 SXM is available on demand from $3.84 per hour.".to_string(),
            source_passage_kind: "provider-page".to_string(),
            evidence_id: None,
            request_id: None,
        },
        QuoteRow {
            provider: "RunPod Secure".to_string(),
            gpu: "H100".to_string(),
            variant: "SXM".to_string(),
            billing: "on-demand".to_string(),
            price_per_hour_usd: 4.39,
            source_url: "https://www.runpod.io/gpu-models/h100-sxm".to_string(),
            checked_at: checked_at.to_string(),
            source_type: "curated".to_string(),
            source_passage: "Rent NVIDIA H100 SXM GPUs from $4.39 /hr".to_string(),
            source_passage_kind: "provider-page".to_string(),
            evidence_id: None,
            request_id: None,
        },
        QuoteRow {
            provider: "Hyperstack".to_string(),
            gpu: "H100".to_string(),
            variant: "PCIe".to_string(),
            billing: "on-demand".to_string(),
            price_per_hour_usd: 2.70,
            source_url: hyperstack_url.to_string(),
            checked_at: checked_at.to_string(),
            source_type: "curated".to_string(),
            source_passage: "On Hyperstack, the NVIDIA H100 costs $2.70/hour for PCIe, $2.80/hour for PCIe with NVLink and $3.84/hour for SXM.".to_string(),
            source_passage_kind: "provider-page".to_string(),
            evidence_id: None,
            request_id: None,
        },
        QuoteRow {
            provider: "Hyperstack".to_string(),
            gpu: "H100".to_string(),
            variant: "SXM".to_string(),
            billing: "reserved".to_string(),
            price_per_hour_usd: 2.72,
            source_url: hyperstack_url.to_string(),
            checked_at: checked_at.to_string(),
            source_type: "curated".to_string(),
            source_passage: "On Hyperstack, reserved NVIDIA H100 SXM is from $2.72 per hour against $3.84 on demand.".to_string(),
            source_passage_kind: "provider-page".to_string(),
            evidence_id: None,
            request_id: None,
        },
        QuoteRow {
            provider: "RunPod Secure".to_string(),
            gpu: "H100".to_string(),
            variant: "PCIe".to_string(),
            billing: "on-demand".to_string(),
            price_per_hour_usd: 2.89,
            source_url: "https://www.runpod.io/pricing".to_string(),
            checked_at: checked_at.to_string(),
            source_type: "curated".to_string(),
            source_passage: String::new(),
            source_passage_kind: String::new(),
            evidence_id: None,
            request_id: None,
        },
    ];

    let notes = vec![
        "Fixed example snapshot checked 2026-12-24 (generatedAt 2026-12-24T00:00:00Z), not a live quote; confirm current rates and availability on each sourceUrl before renting.".to_string(),
        "Rejected rows are cheaper but not comparable (different variant or billing) and are never ranked; they appear only in rejectedQuotes with rejectionReasons.".to_string(),
        "Paid GET /api/quote returns current sourced comparison (with live RunPod pricing where available).".to_string(),
    ];

    let mut out = build_comparison(
        "H100",
        168,
        "SXM",
        "on-demand",
        candidates,
        notes,
        "2026-12-24T00:00:00Z",
    );
    if let Value::Object(ref mut map) = out {
        map.insert(
            "wedge".to_string(),
            json!("RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price."),
        );
        map.insert(
            "verdict".to_string(),
            json!("Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52."),
        );
        map.insert(
            "proof".to_string(),
            json!({
                "liveReplayUrl": "https://rackcite.sieralabs.com/api/replay",
                "mainnetQuoteChallengeUrl": "https://rackcite.sieralabs.com/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand",
                "mainnetQuoteChallenge": "Unpaid GET returns the live HTTP 402 x402 challenge on Monad mainnet (eip155:143, 0.02 USDC). No mainnet payment or settlement is claimed.",
                "receiptsUrl": "https://rackcite.sieralabs.com/receipts",
                "testnetSettlement": {
                    "label": "Testnet only (Monad testnet eip155:10143): one x402 exact settle of 0.02 USDC proved the paid flow end to end. This is not a mainnet payment.",
                    "network": "eip155:10143",
                    "amountUsdc": "0.02",
                    "txHash": "0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c",
                    "receiptId": "4e9c929b-e22c-4ac3-b3ea-3721b527d7b4"
                }
            }),
        );
        map.insert("replay".to_string(), json!(true));
        map.insert("free".to_string(), json!(true));
        map.insert("example".to_string(), json!(true));
    }
    out
}

/// Providers that have a request-time live API fetch, derived from catalog mappings.
pub fn live_provider_names() -> Vec<String> {
    let mut out = Vec::new();
    if catalog::CATALOG.iter().any(|v| v.runpod_id.is_some()) {
        out.push("RunPod Secure".to_string());
        out.push("RunPod Community".to_string());
    }
    if catalog::CATALOG.iter().any(|v| v.vast_name.is_some()) {
        out.push("Vast.ai".to_string());
    }
    out
}

/// Distinct provider names present in the curated snapshot (plus live providers
/// for completeness), in first-seen order. Derived at request time from
/// data/quotes.json — never hardcoded counts.
pub fn provider_names() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for row in load_curated_rows().unwrap_or_default() {
        if !out.iter().any(|p| p.eq_ignore_ascii_case(&row.provider)) {
            out.push(row.provider);
        }
    }
    for live in live_provider_names() {
        if !out.iter().any(|p| p.eq_ignore_ascii_case(&live)) {
            out.push(live);
        }
    }
    out
}

/// Per-provider freshness summary derived at request time from data/quotes.json
/// metadata and catalog live mappings. Counts and dates are never hardcoded.
pub fn provider_freshness_json(now_unix: i64) -> Value {
    let rows = load_curated_rows().unwrap_or_default();
    let live = live_provider_names();
    let mut order: Vec<String> = Vec::new();
    for row in &rows {
        if !order.iter().any(|p| p.eq_ignore_ascii_case(&row.provider)) {
            order.push(row.provider.clone());
        }
    }
    for l in &live {
        if !order.iter().any(|p| p.eq_ignore_ascii_case(l)) {
            order.push(l.clone());
        }
    }
    let entries: Vec<Value> = order
        .iter()
        .map(|provider| {
            let p_rows: Vec<&QuoteRow> = rows
                .iter()
                .filter(|r| r.provider.eq_ignore_ascii_case(provider))
                .collect();
            let has_live = live.iter().any(|l| l.eq_ignore_ascii_case(provider));
            let mut variants: Vec<String> = Vec::new();
            let mut newest: Option<&str> = None;
            let mut oldest: Option<&str> = None;
            let mut labelled = 0usize;
            let mut excluded = 0usize;
            let mut stale_live = 0usize;
            let mut fresh_live = 0usize;
            for r in &p_rows {
                let key = format!("{}|{}", r.gpu, r.variant);
                if !variants.iter().any(|v| v == &key) {
                    variants.push(key);
                }
                newest = Some(match newest {
                    Some(prev) if prev >= r.checked_at.as_str() => prev,
                    _ => r.checked_at.as_str(),
                });
                oldest = Some(match oldest {
                    Some(prev) if prev <= r.checked_at.as_str() => prev,
                    _ => r.checked_at.as_str(),
                });
                let is_live_row = is_live_source_type(&r.source_type);
                let age = checked_age_seconds(&r.checked_at, now_unix);
                if freshness_exclusion_reason(r, now_unix).is_some() {
                    excluded += 1;
                } else if is_live_row {
                    fresh_live += 1;
                } else if age > CURATED_LABEL_THRESHOLD_SECS {
                    labelled += 1;
                }
                if is_live_row && age > LIVE_ROW_MAX_AGE_SECS {
                    stale_live += 1;
                }
            }
            let row_count = p_rows.len();
            let state = if row_count == 0 {
                "no-rows"
            } else if excluded == row_count {
                "all-excluded"
            } else if excluded > 0 {
                "some-excluded"
            } else if labelled > 0 {
                "some-labelled"
            } else {
                "fresh"
            };
            json!({
                "provider": provider,
                "sourceType": if has_live { "live-api" } else { "curated" },
                "liveFetch": has_live,
                "rowCount": row_count,
                "curatedRowCount": p_rows.iter().filter(|r| !is_live_source_type(&r.source_type)).count(),
                "variantCount": variants.len(),
                "newestCheckedAt": newest,
                "oldestCheckedAt": oldest,
                "labelledCuratedCount": labelled,
                "excludedCount": excluded,
                "staleLiveRowCount": stale_live,
                "freshLiveRowCount": fresh_live,
                "freshnessState": state,
            })
        })
        .collect();
    json!({
        "generatedAt": rfc3339_from_unix(now_unix.max(0) as u64),
        "providerCount": entries.len(),
        "providers": entries,
        "freshnessSla": {
            "liveApiMaxAgeSeconds": LIVE_ROW_MAX_AGE_SECS,
            "curatedLabelAfterSeconds": CURATED_LABEL_THRESHOLD_SECS,
            "curatedExcludeAfterSeconds": CURATED_MAX_AGE_SECS,
        },
        "notes": "Derived at request time from data/quotes.json row metadata and catalog live mappings; never hardcoded counts or dates. sourceType live-api means a request-time live API fetch exists for that provider (curated rows are fallback snapshots); curated means curated snapshots only. labelledCuratedCount = curated rows older than 7 days still included and labelled with checkedDate; excludedCount = rows excluded by the freshness SLA (curated older than 30 days or stale live-api rows). Per-provider verdict accuracy lives in /api/verdict-accuracy byProvider."
    })
}

pub(crate) fn load_curated_rows() -> Result<Vec<QuoteRow>, String> {
    if let Ok(raw) = std::fs::read_to_string("data/quotes.json") {
        if let Ok(parsed) = serde_json::from_str::<CuratedFile>(&raw) {
            return Ok(parsed.quotes);
        }
    }
    serde_json::from_str::<CuratedFile>(CURATED_JSON)
        .map(|file| file.quotes)
        .map_err(|e| format!("parse error: {e}"))
}

async fn fetch_live_runpod(
    client: &reqwest::Client,
    entry: &GpuVariant,
) -> Result<Vec<QuoteRow>, String> {
    #[cfg(test)]
    LIVE_RUNPOD_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if entry.runpod_id.is_none() {
        return Err(format!("no live RunPod mapping for {} {}", entry.gpu, entry.variant));
    }

    let payload = json!({
        "query": "query { gpuTypes { id secureCloud communityCloud securePrice communityPrice } }"
    });

    let work = async {
        let response = client
            .post(RUNPOD_GRAPHQL_URL)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("HTTP request error: {e}"))?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!("HTTP status {status}"));
        }

        let body: Value = response
            .json()
            .await
            .map_err(|e| format!("JSON decode error: {e}"))?;

        parse_runpod_live(&body, entry, &now_rfc3339())
    };

    match tokio::time::timeout(Duration::from_secs(LIVE_TIMEOUT_SECS), work).await {
        Ok(result) => result,
        Err(_) => Err(format!("timed out after {LIVE_TIMEOUT_SECS}s")),
    }
}

/// Pure parser for the RunPod public GraphQL response (testable without network).
/// Emits a tier only when its cloud flag is true AND its price is finite and > 0;
/// placeholder prices attached to unavailable tiers are never emitted.
fn parse_runpod_live(
    body: &Value,
    entry: &GpuVariant,
    checked_at: &str,
) -> Result<Vec<QuoteRow>, String> {
    if let Some(errors) = body.get("errors").and_then(Value::as_array) {
        if !errors.is_empty() {
            let msg = errors[0]
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown GraphQL error");
            return Err(format!("GraphQL error: {msg}"));
        }
    }

    let target_id = entry
        .runpod_id
        .ok_or_else(|| format!("no RunPod mapping for {} {}", entry.gpu, entry.variant))?;

    let gpu_types = body
        .pointer("/data/gpuTypes")
        .and_then(Value::as_array)
        .ok_or_else(|| "response missing data.gpuTypes array".to_string())?;

    let gpu_type = gpu_types
        .iter()
        .find(|g| g.get("id").and_then(Value::as_str) == Some(target_id))
        .ok_or_else(|| format!("gpuType '{target_id}' not found in RunPod response"))?;

    let mut rows = Vec::new();
    let tiers = [
        ("RunPod Secure", "secureCloud", "securePrice"),
        ("RunPod Community", "communityCloud", "communityPrice"),
    ];
    for (provider, flag_field, price_field) in tiers {
        let cloud_enabled = gpu_type
            .get(flag_field)
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let price = gpu_type.get(price_field).and_then(Value::as_f64);
        if cloud_enabled {
            if let Some(price) = price.filter(|p| p.is_finite() && *p > 0.0) {
                let rounded_price = (price * 100.0).round() / 100.0;
                rows.push(QuoteRow {
                    provider: provider.to_string(),
                    gpu: entry.gpu.to_string(),
                    variant: entry.variant.to_string(),
                    billing: "on-demand".to_string(),
                    price_per_hour_usd: rounded_price,
                    source_url: RUNPOD_SOURCE_URL.to_string(),
                    checked_at: checked_at.to_string(),
                    source_type: "live-api".to_string(),
                    source_passage: format!(
                        "gpuTypes[id=\"{target_id}\"].{price_field} = {rounded_price:.2}"
                    ),
                    source_passage_kind: "live-api-field".to_string(),
                    evidence_id: None,
                    request_id: None,
                });
            }
        }
    }

    Ok(rows)
}

/// Minimal RFC 3986 percent-encoder for URL query values (no external crate).
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

async fn fetch_live_vast(
    client: &reqwest::Client,
    entry: &GpuVariant,
    hours: u64,
) -> Result<Option<QuoteRow>, String> {
    #[cfg(test)]
    LIVE_VAST_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let vast_name = entry
        .vast_name
        .ok_or_else(|| format!("no Vast.ai mapping for {} {}", entry.gpu, entry.variant))?;
    let query = json!({
        "verified": {"eq": true},
        "rentable": {"eq": true},
        "num_gpus": {"eq": 1},
        "gpu_name": {"eq": vast_name},
        "duration": {"gte": hours.saturating_mul(3600)},
        "order": [["dph_total", "asc"]]
    });
    let query_json =
        serde_json::to_string(&query).map_err(|e| format!("query encode error: {e}"))?;
    let url = format!("{VAST_BUNDLES_URL}?q={}", percent_encode(&query_json));

    let work = async {
        let response = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("HTTP request error: {e}"))?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!("HTTP status {status}"));
        }

        let body: Value = response
            .json()
            .await
            .map_err(|e| format!("JSON decode error: {e}"))?;

        Ok(parse_vast_live(&body, entry, &now_rfc3339(), hours.saturating_mul(3600)))
    };

    match tokio::time::timeout(Duration::from_secs(LIVE_TIMEOUT_SECS), work).await {
        Ok(result) => result,
        Err(_) => Err(format!("timed out after {LIVE_TIMEOUT_SECS}s")),
    }
}

/// Pure parser for the Vast.ai bundles response. Picks the cheapest offer whose
/// `gpu_ram` (MB) is within 92%..108% of the catalog `memory_gb * 1024` so modded
/// or wrong-memory listings are never mixed in. Keeps full f64 `dph_total`.
fn parse_vast_live(body: &Value, entry: &GpuVariant, checked_at: &str, min_duration_secs: u64) -> Option<QuoteRow> {
    let vast_name = entry.vast_name?;
    let offers = body.get("offers").and_then(Value::as_array)?;
    let expected_mb = entry.memory_gb as f64 * 1024.0;

    let mut best: Option<(f64, f64, &Value)> = None;
    for offer in offers {
        let Some(price) = offer.get("dph_total").and_then(Value::as_f64) else {
            continue;
        };
        let Some(ram) = offer.get("gpu_ram").and_then(Value::as_f64) else {
            continue;
        };
        if !price.is_finite() || price <= 0.0 || !ram.is_finite() {
            continue;
        }
        if ram < expected_mb * 0.92 || ram > expected_mb * 1.08 {
            continue;
        }
        // Listing must cover the whole requested rental; unknown duration is not comparable.
        let Some(duration) = offer.get("duration").and_then(Value::as_f64) else {
            continue;
        };
        if !duration.is_finite() || duration < min_duration_secs as f64 {
            continue;
        }
        match &best {
            Some((best_price, _, _)) if price >= *best_price => {}
            _ => best = Some((price, ram, offer)),
        }
    }

    let (price, ram, offer) = best?;
    let id_text = match offer.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "unknown".to_string(),
    };
    let ram_text = if ram.fract() == 0.0 {
        format!("{ram:.0}")
    } else {
        ram.to_string()
    };

    Some(QuoteRow {
        provider: "Vast.ai".to_string(),
        gpu: entry.gpu.to_string(),
        variant: entry.variant.to_string(),
        billing: "on-demand".to_string(),
        price_per_hour_usd: price,
        source_url: VAST_SOURCE_URL.to_string(),
        checked_at: checked_at.to_string(),
        source_type: "live-api".to_string(),
        source_passage: format!(
            "offers[id={id_text}].dph_total = {price:.4} (gpu_name=\"{vast_name}\", gpu_ram={ram_text}MB, num_gpus=1, verified=true, rentable=true, duration>={}h; cheapest verified listing covering the requested hours, marketplace host varies)",
            min_duration_secs / 3600
        ),
        source_passage_kind: "live-api-field".to_string(),
        evidence_id: None,
        request_id: None,
    })
}

pub(crate) fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    rfc3339_from_unix(secs)
}

/// Convert Unix seconds to an RFC3339 UTC string without external date crates.
pub(crate) fn rfc3339_from_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(provider: &str, gpu: &str, variant: &str, billing: &str, price: f64) -> QuoteRow {
        QuoteRow {
            provider: provider.to_string(),
            gpu: gpu.to_string(),
            variant: variant.to_string(),
            billing: billing.to_string(),
            price_per_hour_usd: price,
            source_url: "https://example.test/pricing".to_string(),
            checked_at: "2026-12-24T00:00:00Z".to_string(),
            source_type: "curated".to_string(),
            source_passage: String::new(),
            source_passage_kind: String::new(),
            evidence_id: None,
            request_id: None,
        }
    }

    #[test]
    fn filters_non_comparable_rows_into_notes() {
        let candidates = vec![
            row("Lambda", "H100", "SXM", "on-demand", 4.89),
            row("RunPod Secure", "H100", "PCIe", "on-demand", 2.89),
            row("SpotHost", "H100", "SXM", "spot", 1.10),
            row("Vast.ai", "H100", "sxm", "On-Demand", 2.21),
            row("OtherGPU", "H200", "SXM", "on-demand", 3.50),
        ];

        let out = build_comparison(
            "H100",
            10,
            "SXM",
            "on-demand",
            candidates,
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );

        let quotes = out["quotes"].as_array().unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0]["provider"], "Vast.ai");
        assert_eq!(quotes[1]["provider"], "Lambda");

        let notes = out["notes"].as_array().unwrap();
        assert!(notes
            .iter()
            .any(|n| n.as_str().unwrap().contains("Rejected RunPod Secure")
                && n.as_str().unwrap().contains("variant PCIe != SXM")));
        assert!(notes
            .iter()
            .any(|n| n.as_str().unwrap().contains("Rejected SpotHost")
                && n.as_str().unwrap().contains("billing spot != on-demand")));
        assert!(notes.iter().any(|n| n
            .as_str()
            .unwrap()
            .contains("Ignored 1 quote row(s) for other GPU models")));
    }

    #[test]
    fn sorts_cheapest_first_and_computes_totals_and_savings() {
        let candidates = vec![
            row("Lambda", "H100", "SXM", "on-demand", 4.89),
            row("Vast.ai", "H100", "SXM", "on-demand", 2.21),
            row("RunPod Community", "H100", "SXM", "on-demand", 2.69),
            row("RunPod Secure", "H100", "SXM", "on-demand", 4.39),
        ];

        let out = build_comparison(
            "H100",
            168,
            "SXM",
            "on-demand",
            candidates,
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );

        assert_eq!(out["cheapestProvider"], "Vast.ai");
        let quotes = out["quotes"].as_array().unwrap();
        assert_eq!(quotes[0]["pricePerHourUsd"], 2.21);
        assert_eq!(quotes[0]["totalUsd"], 371.28);
        assert_eq!(quotes[1]["totalUsd"], 451.92);
        assert_eq!(quotes[3]["totalUsd"], 821.52);
        assert_eq!(out["savingsVsMostExpensiveUsd"], 450.24);
        for q in quotes {
            assert!(q.get("sourceUrl").is_some());
            assert!(q.get("checkedAt").is_some());
            assert_eq!(q["sourceType"], "curated");
        }
    }

    #[test]
    fn handles_empty_comparable_set_honestly() {
        let candidates = vec![row("RunPod Secure", "H100", "PCIe", "on-demand", 2.89)];
        let out = build_comparison(
            "H100",
            24,
            "NVL",
            "on-demand",
            candidates,
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );

        assert_eq!(out["quotes"].as_array().unwrap().len(), 0);
        assert!(out["cheapestProvider"].is_null());
        assert_eq!(out["savingsVsMostExpensiveUsd"], 0.0);
        assert!(out["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("No comparable quotes found")));
    }

    #[test]
    fn rejects_invalid_prices() {
        let candidates = vec![
            row("BadZero", "H100", "SXM", "on-demand", 0.0),
            row("Good", "H100", "SXM", "on-demand", 3.0),
        ];
        let out = build_comparison(
            "H100",
            5,
            "SXM",
            "on-demand",
            candidates,
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert_eq!(out["quotes"].as_array().unwrap().len(), 1);
        assert_eq!(out["cheapestProvider"], "Good");
        assert!(out["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("invalid price")));
    }

    #[test]
    fn parses_runpod_graphql_fixture_without_network() {
        let entry = catalog::lookup_variant("H100", "SXM").unwrap();
        let body = json!({
            "data": {
                "gpuTypes": [
                    {"id": "NVIDIA H100 80GB HBM3", "secureCloud": true, "communityCloud": true, "securePrice": 4.39, "communityPrice": 2.69},
                    {"id": "NVIDIA H100 PCIe", "secureCloud": true, "communityCloud": false, "securePrice": 2.89, "communityPrice": 1.99}
                ]
            }
        });
        let rows = parse_runpod_live(&body, entry, "2026-12-24T12:00:00Z").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].provider, "RunPod Secure");
        assert_eq!(rows[0].gpu, "H100");
        assert_eq!(rows[0].variant, "SXM");
        assert_eq!(rows[0].price_per_hour_usd, 4.39);
        assert_eq!(rows[0].source_type, "live-api");
        assert_eq!(rows[1].provider, "RunPod Community");
        assert_eq!(rows[1].price_per_hour_usd, 2.69);
        for r in &rows {
            assert_eq!(r.source_passage_kind, "live-api-field");
            assert!(
                r.source_passage.contains("securePrice")
                    || r.source_passage.contains("communityPrice")
            );
        }
        assert_eq!(
            rows[0].source_passage,
            "gpuTypes[id=\"NVIDIA H100 80GB HBM3\"].securePrice = 4.39"
        );
        assert!(rows[1].source_passage.contains("communityPrice"));

        let err_body = json!({"errors": [{"message": "rate limited"}]});
        assert!(parse_runpod_live(&err_body, entry, "2026-12-24T12:00:00Z").is_err());
        assert!(parse_runpod_live(
            &json!({"data": {}}),
            entry,
            "2026-12-24T12:00:00Z"
        )
        .is_err());
    }

    #[test]
    fn runpod_cloud_flags_gate_placeholder_prices() {
        let entry = catalog::lookup_variant("H200", "SXM").unwrap();
        let placeholder_only = json!({
            "data": {
                "gpuTypes": [
                    {"id": "NVIDIA H200", "secureCloud": false, "communityCloud": false, "securePrice": 4.50, "communityPrice": 3.99}
                ]
            }
        });
        let rows = parse_runpod_live(&placeholder_only, entry, "2026-12-24T12:00:00Z").unwrap();
        assert!(rows.is_empty());

        let only_secure = json!({
            "data": {
                "gpuTypes": [
                    {"id": "NVIDIA H200", "secureCloud": true, "communityCloud": false, "securePrice": 5.123, "communityPrice": 3.99}
                ]
            }
        });
        let rows = parse_runpod_live(&only_secure, entry, "2026-12-24T12:00:00Z").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider, "RunPod Secure");
        assert_eq!(rows[0].gpu, "H200");
        assert_eq!(rows[0].variant, "SXM");
    }

    #[test]
    fn vast_live_picks_cheapest_offer_passing_ram_filter() {
        let entry = catalog::lookup_variant("RTX4090", "standard").unwrap();
        // Target RAM = 24 * 1024 = 24576 MB; 48GB modded (~49152 MB) is outside 92..108%.
        let body = json!({
            "offers": [
                {"id": 101, "gpu_name": "RTX 4090", "gpu_ram": 49152, "dph_total": 0.25, "duration": 900000},
                {"id": 102, "gpu_name": "RTX 4090", "gpu_ram": 24576, "dph_total": 0.4321, "duration": 900000},
                {"id": 103, "gpu_name": "RTX 4090", "gpu_ram": 24000, "dph_total": 0.30, "duration": 3600}
            ]
        });
        let row = parse_vast_live(&body, entry, "2026-12-24T12:00:00Z", 24 * 3600).unwrap();
        assert_eq!(row.provider, "Vast.ai");
        assert_eq!(row.gpu, "RTX4090");
        assert_eq!(row.variant, "standard");
        assert_eq!(row.price_per_hour_usd, 0.4321);
        assert_eq!(row.source_type, "live-api");
        assert_eq!(row.source_url, "https://vast.ai/pricing");
        assert_eq!(row.source_passage_kind, "live-api-field");
        assert!(row.source_passage.contains("offers[id=102].dph_total = 0.4321"));
        assert!(row.source_passage.contains("gpu_ram=24576MB"));

        let no_match = json!({
            "offers": [
                {"id": 201, "gpu_ram": 49152, "dph_total": 0.25},
                {"id": 202, "gpu_ram": 8192, "dph_total": 0.10}
            ]
        });
        assert!(parse_vast_live(&no_match, entry, "2026-12-24T12:00:00Z", 24 * 3600).is_none());
        assert!(parse_vast_live(&json!({}), entry, "2026-12-24T12:00:00Z", 24 * 3600).is_none());
    }

    #[test]
    fn vast_a100_sxm4_ram_filter_rejects_80gb_offers() {
        let entry = catalog::lookup_variant("A100", "SXM-40GB").unwrap();
        let body = json!({
            "offers": [
                {"id": 1, "gpu_ram": 81920, "dph_total": 1.10, "duration": 90000},
                {"id": 2, "gpu_ram": 40960, "dph_total": 1.35, "duration": 90000}
            ]
        });
        let row = parse_vast_live(&body, entry, "2026-12-24T12:00:00Z", 24 * 3600).unwrap();
        assert_eq!(row.price_per_hour_usd, 1.35);
    }

    #[test]
    fn percent_encoder_encodes_json_reserved_characters() {
        assert_eq!(percent_encode("{\"a\":1}"), "%7B%22a%22%3A1%7D");
        assert_eq!(percent_encode("A100 PCIE"), "A100%20PCIE");
    }

    #[test]
    fn embedded_curated_snapshot_is_valid() {
        let rows = load_curated_rows().unwrap();
        assert_eq!(rows.len(), 103);
        // Every catalog GPU has at least one sourced curated fallback row.
        for gpu in crate::catalog::gpu_list() {
            assert!(rows.iter().any(|r| r.gpu == gpu), "no curated row for {gpu}");
        }
        assert!(rows.iter().all(|r| r.source_type == "curated"
            && !r.source_url.is_empty()
            && r.checked_at.starts_with("2026-12-24")
            && r.price_per_hour_usd > 0.0));
        assert!(rows.iter().any(|r| r.provider == "Vast.ai"
            && r.variant == "SXM"
            && r.price_per_hour_usd == 2.21));
        assert!(rows.iter().any(|r| r.provider == "Lambda"
            && r.variant == "PCIe"
            && r.price_per_hour_usd == 3.79));
        assert!(rows.iter().any(|r| r.provider == "Lambda"
            && r.gpu == "B200"
            && r.variant == "SXM"
            && r.price_per_hour_usd == 7.99
            && r.source_passage_kind == "provider-page"));
        assert!(rows.iter().any(|r| r.provider == "Hyperstack"
            && r.gpu == "H100"
            && r.variant == "SXM"
            && r.price_per_hour_usd == 3.84
            && r.source_url == "https://www.hyperstack.cloud/nvidia-h100-sxm"));
        assert!(rows.iter().any(|r| r.provider == "Shadeform"
            && r.gpu == "GH200"
            && r.variant == "standard"
            && r.price_per_hour_usd == 2.29
            && r.source_passage_kind == "live-api-field"));
    }

    #[test]
    fn new_provider_rows_are_sourced_exact_1x_variant_mappings() {
        let rows = load_curated_rows().unwrap();
        let hyperstack: Vec<&QuoteRow> =
            rows.iter().filter(|r| r.provider == "Hyperstack").collect();
        let shadeform: Vec<&QuoteRow> =
            rows.iter().filter(|r| r.provider == "Shadeform").collect();
        assert_eq!(hyperstack.len(), 9);
        assert_eq!(shadeform.len(), 15);
        for r in &hyperstack {
            assert_eq!(r.billing, "on-demand");
            assert_eq!(r.source_type, "curated");
            assert_eq!(r.source_passage_kind, "provider-page");
            assert!(r.source_url.starts_with("https://www.hyperstack.cloud/"));
            assert_eq!(r.checked_at, "2026-12-24T20:06:59Z");
            assert!(r.source_passage.contains('$'), "passage: {}", r.source_passage);
            assert!(
                crate::catalog::CATALOG
                    .iter()
                    .any(|v| v.gpu == r.gpu && v.variant == r.variant),
                "{} {} not an exact catalog variant",
                r.gpu,
                r.variant
            );
        }
        for r in &shadeform {
            assert_eq!(r.billing, "on-demand");
            assert_eq!(r.source_type, "curated");
            assert_eq!(r.source_passage_kind, "live-api-field");
            assert_eq!(r.source_url, "https://api.shadeform.ai/v1/instances/types");
            assert_eq!(r.checked_at, "2026-12-24T20:07:07Z");
            assert!(
                r.source_passage.contains("hourly_price")
                    && r.source_passage.contains("configuration.num_gpus = 1"),
                "Shadeform passage must be a 1x GPU listing: {}",
                r.source_passage
            );
            assert!(
                crate::catalog::CATALOG
                    .iter()
                    .any(|v| v.gpu == r.gpu && v.variant == r.variant),
                "{} {} not an exact catalog variant",
                r.gpu,
                r.variant
            );
        }
    }

    #[test]
    fn provider_freshness_derives_per_provider_counts_at_request_time() {
        // 2026-12-24T21:00:00Z
        let now = 1_798_146_000i64;
        let f = provider_freshness_json(now);
        assert_eq!(f["providerCount"], 6);
        let providers = f["providers"].as_array().unwrap();
        let find = |name: &str| -> &Value {
            providers.iter().find(|p| p["provider"] == name).unwrap()
        };
        let runpod = find("RunPod Secure");
        assert_eq!(runpod["sourceType"], "live-api");
        assert_eq!(runpod["liveFetch"], true);
        assert_eq!(runpod["rowCount"], 34);
        assert_eq!(runpod["excludedCount"], 0);
        assert_eq!(runpod["freshnessState"], "fresh");

        let vast = find("Vast.ai");
        assert_eq!(vast["sourceType"], "live-api");
        assert_eq!(vast["rowCount"], 2);

        let lambda = find("Lambda");
        assert_eq!(lambda["sourceType"], "curated");
        assert_eq!(lambda["liveFetch"], false);
        assert_eq!(lambda["rowCount"], 9);

        let hyperstack = find("Hyperstack");
        assert_eq!(hyperstack["sourceType"], "curated");
        assert_eq!(hyperstack["rowCount"], 9);
        assert_eq!(hyperstack["newestCheckedAt"], "2026-12-24T20:06:59Z");

        let shadeform = find("Shadeform");
        assert_eq!(shadeform["sourceType"], "curated");
        assert_eq!(shadeform["rowCount"], 15);
        assert_eq!(shadeform["variantCount"], 15);
        assert_eq!(shadeform["newestCheckedAt"], "2026-12-24T20:07:07Z");

        let total: u64 = providers
            .iter()
            .map(|p| p["rowCount"].as_u64().unwrap())
            .sum();
        assert_eq!(total, 103);

        // Eight days later curated rows are still included but labelled.
        let labelled = provider_freshness_json(now + 8 * 86_400);
        let lambda8 = labelled["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["provider"] == "Lambda")
            .unwrap();
        assert_eq!(lambda8["excludedCount"], 0);
        assert_eq!(lambda8["labelledCuratedCount"], 9);
        assert_eq!(lambda8["freshnessState"], "some-labelled");

        // 31 days later curated rows are excluded entirely.
        let excluded = provider_freshness_json(now + 31 * 86_400);
        let lambda31 = excluded["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["provider"] == "Lambda")
            .unwrap();
        assert_eq!(lambda31["excludedCount"], 9);
        assert_eq!(lambda31["freshnessState"], "all-excluded");
    }

    #[test]
    fn new_provider_rows_rank_only_on_exact_variant_and_billing() {
        let rows = load_curated_rows().unwrap();
        let gh200: Vec<QuoteRow> = rows
            .iter()
            .filter(|r| {
                r.gpu == "GH200"
                    && r.variant == "standard"
                    && r.billing == "on-demand"
                    && !r.provider.contains("RunPod")
            })
            .cloned()
            .collect();
        let comparison = build_comparison(
            "GH200",
            168,
            "standard",
            "on-demand",
            gh200,
            Vec::new(),
            "2026-12-24T21:00:00Z",
        );
        assert_eq!(comparison["cheapestProvider"], "Shadeform");
        let quotes = comparison["quotes"].as_array().unwrap();
        assert!(quotes.iter().all(|q| q["comparable"] == true));
        assert!(quotes.iter().any(|q| q["provider"] == "Lambda" && q["pricePerHourUsd"] == 2.59));

        let h100_sxm: Vec<QuoteRow> = rows
            .iter()
            .filter(|r| {
                r.gpu == "H100"
                    && r.variant == "SXM"
                    && r.billing == "on-demand"
                    && !r.provider.contains("RunPod")
                    && r.provider != "Vast.ai"
            })
            .cloned()
            .collect();
        let h100 = build_comparison(
            "H100",
            168,
            "SXM",
            "on-demand",
            h100_sxm,
            Vec::new(),
            "2026-12-24T21:00:00Z",
        );
        assert_eq!(h100["cheapestProvider"], "Hyperstack");
        assert!(h100["quotes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["provider"] == "Hyperstack"
                && q["pricePerHourUsd"] == 3.84
                && q["totalUsd"] == 645.12
                && q["sourceUrl"] == "https://www.hyperstack.cloud/nvidia-h100-sxm"));
    }

    #[test]
    fn rfc3339_conversion_is_correct() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_798_070_400), "2026-12-24T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_798_070_399), "2026-12-23T23:59:59Z");
        let now = now_rfc3339();
        assert!(now.ends_with('Z') && now.len() == 20 && now.starts_with("20"));
    }

    fn assert_valid_hash(q: &Value) {
        let hash = q["snapshotHash"].as_str().unwrap();
        assert_eq!(hash.len(), 64);
        assert!(hash
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(q["snapshotHashAlgorithm"], "sha256");
        assert!(!q["sourcePassage"].as_str().unwrap().is_empty());
        assert!(!q["sourcePassageKind"].as_str().unwrap().is_empty());

        let price_cents = (q["pricePerHourUsd"].as_f64().unwrap() * 100.0).round() as i64;
        let recomputed = snapshot_hash(
            q["provider"].as_str().unwrap(),
            q["gpu"].as_str().unwrap(),
            q["variant"].as_str().unwrap(),
            q["billing"].as_str().unwrap(),
            price_cents,
            q["sourceUrl"].as_str().unwrap(),
            q["checkedAt"].as_str().unwrap(),
            q["sourceType"].as_str().unwrap(),
            q["sourcePassageKind"].as_str().unwrap(),
            q["sourcePassage"].as_str().unwrap(),
        );
        assert_eq!(hash, recomputed);
    }

    #[test]
    fn provider_page_kind_without_passage_becomes_curated_snapshot() {
        let mut r = row("Lambda", "H100", "SXM", "on-demand", 4.89);
        r.source_passage_kind = "provider-page".to_string();
        let (passage, kind) = effective_passage(&r);
        assert_eq!(kind, "curated-snapshot");
        assert!(passage.contains("Lambda H100 SXM on-demand: $4.89 per GPU-hour"));
    }

    #[test]
    fn accepted_and_rejected_rows_carry_verifiable_passages_and_hashes() {
        let mut custom = row("Lambda", "H100", "SXM", "on-demand", 4.89);
        custom.source_passage = "H100 SXM from $4.89/hr".to_string();
        custom.source_passage_kind = "provider-page".to_string();
        let candidates = vec![
            row("Vast.ai", "H100", "SXM", "on-demand", 2.21),
            custom,
            row("RunPod Secure", "H100", "PCIe", "on-demand", 2.89),
            row("BadZero", "H100", "SXM", "on-demand", 0.0),
        ];
        let out = build_comparison(
            "H100",
            10,
            "SXM",
            "on-demand",
            candidates,
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );

        let quotes = out["quotes"].as_array().unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0]["comparable"], true);
        assert_eq!(quotes[0]["sourcePassageKind"], "curated-snapshot");
        assert!(quotes[0]["sourcePassage"]
            .as_str()
            .unwrap()
            .contains("Vast.ai H100 SXM on-demand: $2.21 per GPU-hour"));
        assert_eq!(quotes[1]["sourcePassage"], "H100 SXM from $4.89/hr");
        assert_eq!(quotes[1]["sourcePassageKind"], "provider-page");
        assert_eq!(quotes[1]["gpu"], "H100");
        assert_eq!(quotes[1]["variant"], "SXM");
        assert_eq!(quotes[1]["billing"], "on-demand");
        for q in quotes {
            assert_valid_hash(q);
        }

        let rejected = out["rejectedQuotes"].as_array().unwrap();
        assert_eq!(rejected.len(), 2);
        for r in rejected {
            assert_eq!(r["comparable"], false);
            assert!(!r["rejectionReasons"].as_array().unwrap().is_empty());
            assert_valid_hash(r);
        }

        // Hash changes when price changes.
        let base = build_comparison(
            "H100",
            10,
            "SXM",
            "on-demand",
            vec![row("Vast.ai", "H100", "SXM", "on-demand", 2.21)],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        let higher = build_comparison(
            "H100",
            10,
            "SXM",
            "on-demand",
            vec![row("Vast.ai", "H100", "SXM", "on-demand", 2.22)],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert_ne!(
            base["quotes"][0]["snapshotHash"],
            higher["quotes"][0]["snapshotHash"]
        );
    }

    #[test]
    fn replay_example_is_deterministic_and_matches_design() {
        let out = replay_example();
        assert_eq!(out, replay_example());
        assert_eq!(out["replay"], true);
        assert_eq!(out["free"], true);
        assert_eq!(out["example"], true);
        assert_eq!(out["generatedAt"], "2026-12-24T00:00:00Z");
        assert_eq!(out["cheapestProvider"], "Hyperstack");
        assert_eq!(out["savingsVsMostExpensiveUsd"], 92.4);
        assert_eq!(
            out["wedge"],
            "RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price."
        );
        assert_eq!(
            out["verdict"],
            "Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52."
        );
        let proof = &out["proof"];
        assert_eq!(
            proof["liveReplayUrl"],
            "https://rackcite.sieralabs.com/api/replay"
        );
        assert_eq!(
            proof["mainnetQuoteChallengeUrl"],
            "https://rackcite.sieralabs.com/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"
        );
        assert_eq!(
            proof["receiptsUrl"],
            "https://rackcite.sieralabs.com/receipts"
        );
        assert!(proof["mainnetQuoteChallenge"]
            .as_str()
            .unwrap()
            .contains("No mainnet payment"));
        let testnet = &proof["testnetSettlement"];
        let testnet_label = testnet["label"].as_str().unwrap();
        assert!(testnet_label.contains("Testnet only"));
        assert!(testnet_label.contains("not a mainnet payment"));
        assert_eq!(testnet["network"], "eip155:10143");
        assert_eq!(testnet["amountUsdc"], "0.02");
        assert_eq!(
            testnet["txHash"],
            "0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c"
        );
        assert_eq!(testnet["receiptId"], "4e9c929b-e22c-4ac3-b3ea-3721b527d7b4");

        let quotes = out["quotes"].as_array().unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0]["provider"], "Hyperstack");
        assert_eq!(quotes[0]["totalUsd"], 645.12);
        assert_eq!(
            quotes[0]["sourcePassage"],
            "NVIDIA H100 SXM is available on demand from $3.84 per hour."
        );
        assert_eq!(quotes[1]["provider"], "RunPod Secure");
        assert_eq!(quotes[1]["totalUsd"], 737.52);
        assert_eq!(
            quotes[1]["sourcePassage"],
            "Rent NVIDIA H100 SXM GPUs from $4.39 /hr"
        );
        for q in quotes {
            assert_eq!(q["comparable"], true);
            assert_eq!(q["sourcePassageKind"], "provider-page");
            assert_valid_hash(q);
        }

        let rejected = out["rejectedQuotes"].as_array().unwrap();
        assert_eq!(rejected.len(), 3);
        let reasons: Vec<String> = rejected
            .iter()
            .map(|r| {
                assert_eq!(r["comparable"], false);
                assert_valid_hash(r);
                r["rejectionReasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .collect();
        assert!(reasons.iter().any(|r| r.contains("PCIe")));
        assert!(reasons.iter().any(|r| r.contains("reserved")));
        assert_eq!(rejected[2]["sourcePassageKind"], "curated-snapshot");

        let notes = out["notes"].as_array().unwrap();
        assert!(notes
            .iter()
            .any(|n| n.as_str().unwrap().contains("not a live quote")));
        assert!(notes
            .iter()
            .any(|n| n.as_str().unwrap().contains("never ranked")));
        assert!(notes
            .iter()
            .any(|n| n.as_str().unwrap().contains("GET /api/quote")));
    }

    #[test]
    fn live_runpod_rows_keep_live_api_field_kind_in_comparison() {
        let body = json!({
            "data": {
                "gpuTypes": [
                    {"id": "NVIDIA H100 80GB HBM3", "secureCloud": true, "communityCloud": true, "securePrice": 4.39, "communityPrice": 2.69}
                ]
            }
        });
        let entry = catalog::lookup_variant("H100", "SXM").unwrap();
        let rows = parse_runpod_live(&body, entry, "2026-12-24T00:00:00Z").unwrap();
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            rows,
            Vec::new(),
            "2026-12-24T00:00:00Z",
        );
        for q in out["quotes"].as_array().unwrap() {
            assert_eq!(q["sourcePassageKind"], "live-api-field");
            assert_valid_hash(q);
        }
    }

    #[test]
    fn overlay_replaces_matching_and_keeps_unmatched_rows() {
        let mut curated = vec![
            row("Lambda", "H100", "SXM", "on-demand", 4.89),
            row("Lambda", "H100", "PCIe", "on-demand", 3.79),
            row("Vast.ai", "H100", "SXM", "on-demand", 2.21),
        ];
        let mut fresh = row("Lambda", "H100", "sxm", "ON-DEMAND", 4.59);
        fresh.source_type = "gateway-evidence".to_string();
        fresh.checked_at = "2026-12-24T12:00:00Z".to_string();
        fresh.evidence_id = Some("ev_123".to_string());
        fresh.request_id = Some("req_123".to_string());
        let extra = row("NewCo", "H100", "SXM", "on-demand", 3.0);

        let merged = overlay_rows(&curated, &[fresh, extra]);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].provider, "Lambda");
        assert_eq!(merged[0].price_per_hour_usd, 4.59);
        assert_eq!(merged[0].evidence_id.as_deref(), Some("ev_123"));
        assert_eq!(merged[1].price_per_hour_usd, 3.79);
        assert_eq!(merged[2].price_per_hour_usd, 2.21);
        assert_eq!(merged[3].provider, "NewCo");

        let out = build_comparison(
            "H100",
            10,
            "SXM",
            "on-demand",
            vec![merged[0].clone()],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert_eq!(out["quotes"][0]["evidenceId"], "ev_123");
        assert_eq!(out["quotes"][0]["requestId"], "req_123");
        assert_valid_hash(&out["quotes"][0]);

        // Confirm curated input is not mutated and PCIe stays untouched by SXM overlay.
        assert_eq!(curated[0].price_per_hour_usd, 4.89);
        curated.clear();
    }

    #[test]
    fn overlay_does_not_cross_gpu_or_drop_unreturned_tiers() {
        let curated = vec![
            row("RunPod Secure", "A100", "PCIe-80GB", "on-demand", 1.50),
            row("RunPod Community", "A100", "PCIe-80GB", "on-demand", 1.10),
            row("RunPod Secure", "H100", "SXM", "on-demand", 4.39),
        ];
        let fresh = row("RunPod Secure", "A100", "PCIe-80GB", "on-demand", 1.79);
        let merged = overlay_rows(&curated, std::slice::from_ref(&fresh));
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].price_per_hour_usd, 1.79);
        assert_eq!(merged[1].price_per_hour_usd, 1.10);
        assert_eq!(merged[2].price_per_hour_usd, 4.39);

        let other_gpu = row("RunPod Secure", "A100", "PCIe-80GB", "on-demand", 1.79);
        let mut h100_only = vec![row("RunPod Secure", "H100", "SXM", "on-demand", 4.39)];
        h100_only = overlay_rows(&h100_only, &[other_gpu]);
        assert_eq!(h100_only.len(), 2);
        assert_eq!(h100_only[0].gpu, "H100");
    }

    fn row_at(source_type: &str, checked_at: &str, price: f64) -> QuoteRow {
        let mut r = row("FreshnessHost", "H100", "SXM", "on-demand", price);
        r.source_type = source_type.to_string();
        r.checked_at = checked_at.to_string();
        r
    }

    #[test]
    fn live_api_freshness_boundary_exactly_60_minutes() {
        // Exactly 60 minutes old is still fresh and included.
        let at_threshold = row_at("live-api", "2026-12-24T11:00:00Z", 2.50);
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![at_threshold],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert_eq!(out["quotes"].as_array().unwrap().len(), 1);
        assert_eq!(out["quotes"][0]["freshness"]["status"], "fresh");
        assert_eq!(out["quotes"][0]["freshness"]["sourceType"], "live-api");
        assert_eq!(out["quotes"][0]["freshness"]["ageSeconds"], 3600);
        assert_eq!(out["quotes"][0]["freshness"]["thresholdSeconds"], 3600);
        assert_eq!(out["freshLiveRowCount"], 1);
        assert!(comparison_has_fresh_live_row(&out));

        // One second past 60 minutes is stale and excluded from ranking/verdict.
        let stale = row_at("live-api", "2026-12-24T10:59:59Z", 1.00);
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![stale],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert!(out["quotes"].as_array().unwrap().is_empty());
        assert!(out["cheapestProvider"].is_null());
        assert_eq!(out["freshLiveRowCount"], 0);
        assert!(!comparison_has_fresh_live_row(&out));
        let rejected = out["rejectedQuotes"].as_array().unwrap();
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0]["freshness"]["status"], "stale");
        assert_eq!(rejected[0]["freshness"]["ageSeconds"], 3601);
        assert!(rejected[0]["rejectionReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.as_str().unwrap().contains("live-api row stale")));
    }

    #[test]
    fn stale_live_row_is_excluded_while_fresh_live_row_ranks() {
        let candidates = vec![
            row_at("live-api", "2026-12-24T10:00:00Z", 0.50), // 2h old -> stale, cheaper
            row_at("live-api", "2026-12-24T11:30:00Z", 3.00), // 30m old -> fresh
        ];
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            candidates,
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        let quotes = out["quotes"].as_array().unwrap();
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0]["pricePerHourUsd"], 3.0);
        assert_eq!(quotes[0]["freshness"]["status"], "fresh");
        assert_eq!(out["cheapestProvider"], "FreshnessHost");
        assert_eq!(out["freshLiveRowCount"], 1);
    }

    #[test]
    fn curated_freshness_boundaries_7d_and_30d() {
        // Exactly 7 days: still curated, age == threshold (not older).
        let at_7d = row_at("curated", "2026-12-17T12:00:00Z", 2.00);
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![at_7d],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        let f = &out["quotes"][0]["freshness"];
        assert_eq!(f["status"], "curated");
        assert_eq!(f["sourceType"], "curated");
        assert_eq!(f["ageSeconds"], 7 * 86_400);
        assert_eq!(f["thresholdSeconds"], 7 * 86_400);
        assert_eq!(f["checkedDate"], "2026-12-17");
        assert_eq!(f["maxAgeSeconds"], 30 * 86_400);

        // 7 days + 1 second: still included, labelled curated with checkedDate.
        let over_7d = row_at("curated", "2026-12-17T11:59:59Z", 2.00);
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![over_7d],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert_eq!(out["quotes"].as_array().unwrap().len(), 1);
        let f = &out["quotes"][0]["freshness"];
        assert_eq!(f["status"], "curated");
        assert_eq!(f["ageSeconds"], 7 * 86_400 + 1);
        assert_eq!(f["checkedDate"], "2026-12-17");

        // Exactly 30 days: still included.
        let at_30d = row_at("curated", "2026-11-24T12:00:00Z", 2.00);
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![at_30d],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert_eq!(out["quotes"].as_array().unwrap().len(), 1);
        assert_eq!(out["quotes"][0]["freshness"]["ageSeconds"], 30 * 86_400);

        // 30 days + 1 second: excluded entirely.
        let over_30d = row_at("curated", "2026-11-24T11:59:59Z", 2.00);
        let out = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![over_30d],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert!(out["quotes"].as_array().unwrap().is_empty());
        assert!(out["cheapestProvider"].is_null());
        assert_eq!(out["freshness"], Value::Null);
        let rejected = out["rejectedQuotes"].as_array().unwrap();
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0]["freshness"]["ageSeconds"], 30 * 86_400 + 1);
        assert!(rejected[0]["rejectionReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.as_str().unwrap().contains("curated row older than 30 days")));
    }

    #[test]
    fn paid_refusal_helper_requires_fresh_live_row() {
        // Curated-only comparison: paid verdict must refuse.
        let curated = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![row_at("curated", "2026-12-24T12:00:00Z", 2.00)],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert!(!comparison_has_fresh_live_row(&curated));
        assert_eq!(curated["quotes"][0]["freshness"]["status"], "curated");

        // Stale gateway-evidence row is excluded, so still no fresh live row.
        let stale = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![row_at("gateway-evidence", "2026-12-24T10:00:00Z", 2.00)],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert!(!comparison_has_fresh_live_row(&stale));

        // Fresh gateway-evidence row counts as live-api fresh.
        let fresh = build_comparison(
            "H100",
            1,
            "SXM",
            "on-demand",
            vec![row_at("gateway-evidence", "2026-12-24T11:30:00Z", 2.00)],
            Vec::new(),
            "2026-12-24T12:00:00Z",
        );
        assert!(comparison_has_fresh_live_row(&fresh));
        assert_eq!(fresh["quotes"][0]["freshness"]["sourceType"], "live-api");
    }
}
