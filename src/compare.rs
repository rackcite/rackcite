use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RUNPOD_GRAPHQL_URL: &str = "https://api.runpod.io/graphql";
const RUNPOD_SOURCE_URL: &str = "https://www.runpod.io/pricing";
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
}

fn default_source_type() -> String {
    "curated".to_string()
}

#[derive(Debug, Deserialize)]
struct CuratedFile {
    quotes: Vec<QuoteRow>,
}

struct ScoredQuote {
    provider: String,
    price_cents: i64,
    total_cents: i64,
    source_url: String,
    checked_at: String,
    source_type: String,
}

/// Entry point required by the backend contract.
pub async fn compare_quotes(gpu: &str, hours: u64, variant: &str, billing: &str) -> Value {
    let generated_at = now_rfc3339();
    let mut notes = Vec::new();

    let mut candidates = match load_curated_rows() {
        Ok(rows) => rows,
        Err(err) => {
            notes.push(format!("Could not load curated snapshot data/quotes.json: {err}."));
            Vec::new()
        }
    };

    if gpu.eq_ignore_ascii_case("H100") {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(LIVE_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        match fetch_live_runpod(&client, variant).await {
            Ok(live_rows) => {
                let live_checked_at = live_rows
                    .first()
                    .map(|r| r.checked_at.clone())
                    .unwrap_or_else(|| generated_at.clone());
                // Replace only comparable curated RunPod rows with live equivalents;
                // non-comparable rows (e.g. other variants) stay so they are reported in notes.
                let live_providers: Vec<String> =
                    live_rows.iter().map(|r| r.provider.clone()).collect();
                candidates.retain(|row| {
                    !live_providers
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(&row.provider))
                });
                candidates.extend(live_rows);
                notes.push(format!(
                    "Live from RunPod public GraphQL API (checked {live_checked_at}): {}; other providers remain curated snapshots checked {CURATED_CHECKED_DATE}.",
                    live_providers.join(", ")
                ));
            }
            Err(err) => {
                notes.push(format!(
                    "Live RunPod fetch failed ({err}); fell back to curated RunPod snapshot in data/quotes.json (checked {CURATED_CHECKED_DATE}, sourceType curated)."
                ));
            }
        }
    } else {
        notes.push(format!(
            "Live RunPod API lookup only runs for H100; using curated snapshot rows only (checked {CURATED_CHECKED_DATE})."
        ));
    }

    notes.push(format!(
        "Curated rows are point-in-time snapshots checked {CURATED_CHECKED_DATE}, not live quotes; confirm current rates and availability on each sourceUrl before renting."
    ));
    notes.push(
        "Marketplace pricing (RunPod Community, Vast.ai) varies by host, location, uptime/reliability and supply; Vast.ai rows are median/typical rates (H100 SXM listings from $1.73/h). Totals cover GPU time only and exclude storage, network egress and taxes."
            .to_string(),
    );

    build_comparison(gpu, hours, variant, billing, candidates, notes, &generated_at)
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
    let mut skipped_other_gpu = 0usize;

    for row in candidates {
        let gpu_matches = row.gpu.eq_ignore_ascii_case(gpu);
        if !gpu_matches {
            skipped_other_gpu += 1;
            continue;
        }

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
            continue;
        }

        let price_cents = (row.price_per_hour_usd * 100.0).round() as i64;
        let total_cents = (row.price_per_hour_usd * hours as f64 * 100.0).round() as i64;
        comparable.push(ScoredQuote {
            provider: row.provider,
            price_cents,
            total_cents,
            source_url: row.source_url,
            checked_at: row.checked_at,
            source_type: row.source_type,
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
            json!({
                "provider": q.provider,
                "pricePerHourUsd": q.price_cents as f64 / 100.0,
                "totalUsd": q.total_cents as f64 / 100.0,
                "sourceUrl": q.source_url,
                "checkedAt": q.checked_at,
                "sourceType": q.source_type,
            })
        })
        .collect();

    json!({
        "gpu": gpu,
        "hours": hours,
        "variant": variant,
        "billing": billing,
        "generatedAt": generated_at,
        "quotes": quotes,
        "cheapestProvider": cheapest_provider,
        "savingsVsMostExpensiveUsd": savings_usd,
        "notes": notes,
    })
}

fn load_curated_rows() -> Result<Vec<QuoteRow>, String> {
    if let Ok(raw) = std::fs::read_to_string("data/quotes.json") {
        if let Ok(parsed) = serde_json::from_str::<CuratedFile>(&raw) {
            return Ok(parsed.quotes);
        }
    }
    serde_json::from_str::<CuratedFile>(CURATED_JSON)
        .map(|file| file.quotes)
        .map_err(|e| format!("parse error: {e}"))
}

fn runpod_gpu_type_id(variant: &str) -> Option<&'static str> {
    if variant.eq_ignore_ascii_case("SXM") {
        Some("NVIDIA H100 80GB HBM3")
    } else if variant.eq_ignore_ascii_case("PCIe") {
        Some("NVIDIA H100 PCIe")
    } else if variant.eq_ignore_ascii_case("NVL") {
        Some("NVIDIA H100 NVL")
    } else {
        None
    }
}

async fn fetch_live_runpod(client: &reqwest::Client, variant: &str) -> Result<Vec<QuoteRow>, String> {
    let target_id = runpod_gpu_type_id(variant)
        .ok_or_else(|| format!("no live RunPod mapping for variant '{variant}'"))?;

    let payload = json!({
        "query": "query { gpuTypes { id displayName securePrice communityPrice } }"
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

        parse_runpod_live(&body, variant, target_id, &now_rfc3339())
    };

    match tokio::time::timeout(Duration::from_secs(LIVE_TIMEOUT_SECS), work).await {
        Ok(result) => result,
        Err(_) => Err(format!("timed out after {LIVE_TIMEOUT_SECS}s")),
    }
}

/// Pure parser for the RunPod public GraphQL response (testable without network).
fn parse_runpod_live(
    body: &Value,
    variant: &str,
    target_id: &str,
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

    let gpu_types = body
        .pointer("/data/gpuTypes")
        .and_then(Value::as_array)
        .ok_or_else(|| "response missing data.gpuTypes array".to_string())?;

    let entry = gpu_types
        .iter()
        .find(|g| g.get("id").and_then(Value::as_str) == Some(target_id))
        .ok_or_else(|| format!("gpuType '{target_id}' not found in RunPod response"))?;

    let mut rows = Vec::new();
    if let Some(price) = entry.get("securePrice").and_then(Value::as_f64) {
        if price.is_finite() && price > 0.0 {
            rows.push(QuoteRow {
                provider: "RunPod Secure".to_string(),
                gpu: "H100".to_string(),
                variant: variant.to_string(),
                billing: "on-demand".to_string(),
                price_per_hour_usd: (price * 100.0).round() / 100.0,
                source_url: RUNPOD_SOURCE_URL.to_string(),
                checked_at: checked_at.to_string(),
                source_type: "live-api".to_string(),
            });
        }
    }
    if let Some(price) = entry.get("communityPrice").and_then(Value::as_f64) {
        if price.is_finite() && price > 0.0 {
            rows.push(QuoteRow {
                provider: "RunPod Community".to_string(),
                gpu: "H100".to_string(),
                variant: variant.to_string(),
                billing: "on-demand".to_string(),
                price_per_hour_usd: (price * 100.0).round() / 100.0,
                source_url: RUNPOD_SOURCE_URL.to_string(),
                checked_at: checked_at.to_string(),
                source_type: "live-api".to_string(),
            });
        }
    }

    if rows.is_empty() {
        return Err(format!(
            "gpuType '{target_id}' has no positive securePrice or communityPrice"
        ));
    }

    Ok(rows)
}

fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    rfc3339_from_unix(secs)
}

/// Convert Unix seconds to an RFC3339 UTC string without external date crates.
fn rfc3339_from_unix(secs: u64) -> String {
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
        assert!(notes.iter().any(|n| n
            .as_str()
            .unwrap()
            .contains("Rejected RunPod Secure")
            && n.as_str().unwrap().contains("variant PCIe != SXM")));
        assert!(notes.iter().any(|n| n
            .as_str()
            .unwrap()
            .contains("Rejected SpotHost")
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
        let body = json!({
            "data": {
                "gpuTypes": [
                    {"id": "NVIDIA H100 80GB HBM3", "displayName": "H100 SXM", "securePrice": 4.39, "communityPrice": 2.69},
                    {"id": "NVIDIA H100 PCIe", "displayName": "H100 PCIe", "securePrice": 2.89, "communityPrice": 1.99}
                ]
            }
        });
        let rows = parse_runpod_live(
            &body,
            "SXM",
            "NVIDIA H100 80GB HBM3",
            "2026-12-24T12:00:00Z",
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].provider, "RunPod Secure");
        assert_eq!(rows[0].price_per_hour_usd, 4.39);
        assert_eq!(rows[0].source_type, "live-api");
        assert_eq!(rows[1].provider, "RunPod Community");
        assert_eq!(rows[1].price_per_hour_usd, 2.69);

        let err_body = json!({"errors": [{"message": "rate limited"}]});
        assert!(parse_runpod_live(
            &err_body,
            "SXM",
            "NVIDIA H100 80GB HBM3",
            "2026-12-24T12:00:00Z"
        )
        .is_err());
        assert!(parse_runpod_live(
            &json!({"data": {}}),
            "SXM",
            "NVIDIA H100 80GB HBM3",
            "2026-12-24T12:00:00Z"
        )
        .is_err());
    }

    #[test]
    fn embedded_curated_snapshot_is_valid() {
        let rows = load_curated_rows().unwrap();
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|r| r.source_type == "curated"
            && !r.source_url.is_empty()
            && r.checked_at.starts_with("2026-12-24")
            && r.price_per_hour_usd > 0.0));
        assert!(rows
            .iter()
            .any(|r| r.provider == "Vast.ai" && r.variant == "SXM" && r.price_per_hour_usd == 2.21));
        assert!(rows
            .iter()
            .any(|r| r.provider == "Lambda" && r.variant == "PCIe" && r.price_per_hour_usd == 3.79));
    }

    #[test]
    fn rfc3339_conversion_is_correct() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_798_070_400), "2026-12-24T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_798_070_399), "2026-12-23T23:59:59Z");
        let now = now_rfc3339();
        assert!(now.ends_with('Z') && now.len() == 20 && now.starts_with("20"));
    }
}
