mod analytics;
mod compare;
mod gateway;
mod inference;
mod perks;
mod receipts;
mod x402;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{RawQuery, State};
use axum::http::header::{HeaderName, HeaderValue, CONTENT_TYPE, HOST};
use axum::http::{StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::extract::Request;
use axum::middleware::{self, Next};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use receipts::{new_receipt_id, Receipt, ReceiptStore};
use x402::{
    encode_base64_json, rfc3339_now, Facilitator, X402Config, DEFAULT_PRICE_ATOMIC, NETWORK,
    USDC_ASSET,
};

const LANDING_HTML: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>RackCite</title></head>
<body>
<main>
  <h1>RackCite</h1>
  <p>Sourced, comparable H100 GPU rental quotes for agents, paid per request via x402.</p>
  <p>Price: 0.02 USDC (20000 atomic units, 6 decimals) on Monad mainnet (eip155:143). Every paid response settles on-chain and includes source URLs, check timestamps, and a settlement receipt.</p>
  <ul>
    <li><a href="/api/preview">GET /api/preview</a> — free redacted sample (no exact prices)</li>
    <li><a href="/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand">GET /api/quote</a> — paid comparison (x402 v2)</li>
    <li><a href="/receipts">GET /receipts</a> — public receipts (settled plus settlement attempts for reconciliation)</li>
    <li><a href="/status">GET /status</a> — integration and RPC perk status</li>
    <li><a href="/docs">GET /docs</a> and <a href="/openapi.json">GET /openapi.json</a> — API documentation</li>
    <li><a href="/health">GET /health</a> — health check</li>
  </ul>
</main>
</body>
</html>"#;

const DOCS_HTML: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>RackCite API Docs</title></head>
<body>
<main>
  <h1>RackCite API</h1>
  <p>Machine-readable OpenAPI spec: <a href="/openapi.json">/openapi.json</a></p>
  <p>Endpoint: <code>GET /api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand</code></p>
  <p>Parameters: <code>gpu</code> (H100, default H100), <code>hours</code> (integer 1..=8760, default 168), <code>variant</code> (SXM or PCIe, default SXM), <code>billing</code> (on-demand only; spot/reserved are not sourced yet; default on-demand).</p>
  <ol>
    <li>Unpaid requests receive HTTP 402 with a base64 <code>PAYMENT-REQUIRED</code> header and a matching x402 v2 JSON body (scheme <code>exact</code>, network <code>eip155:143</code>, amount <code>20000</code> atomic USDC).</li>
    <li>Sign the payment requirements with an EIP-712 wallet supporting USDC (name <code>USDC</code>, version <code>2</code>) and retry with header <code>PAYMENT-SIGNATURE: base64(JSON.stringify(paymentPayload))</code>.</li>
    <li>The server verifies and settles via the configured x402 facilitator. It fails closed: on any verify or settle failure you get another 402 and no quote data.</li>
    <li>On success, the response body is the comparison JSON plus a <code>receipt</code> object, and the base64 <code>PAYMENT-RESPONSE</code> header carries the facilitator settle result.</li>
  </ol>
  <p>Only comparable quotes (same variant and billing model, with a source URL and check time) are ranked. Non-comparable listings are listed under <code>rejectedQuotes</code> (and explained in <code>notes</code>), never mixed into the ranking.</p>
  <p>RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price. Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52. Free example: <a href="/api/replay"><code>GET /api/replay</code></a> — no payment. Returns a deterministic example comparison (Hyperstack $3.84/h = $645.12 vs RunPod Secure $4.39/h = $737.52 for 168h H100 SXM on-demand) with exact <code>sourcePassage</code> text and three cheaper non-comparable rows under <code>rejectedQuotes</code>. Live URLs: <a href="https://rackcite.sieralabs.com/api/replay">https://rackcite.sieralabs.com/api/replay</a>, mainnet quote challenge (unpaid GET returns HTTP 402 x402 on Monad mainnet eip155:143, 0.02 USDC; no mainnet payment claimed): <a href="https://rackcite.sieralabs.com/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand">https://rackcite.sieralabs.com/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand</a>, receipts: <a href="https://rackcite.sieralabs.com/receipts">https://rackcite.sieralabs.com/receipts</a>. Testnet only (Monad testnet eip155:10143): one x402 exact settle of 0.02 USDC proved the paid flow end to end — tx hash <code>0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c</code>, receipt <code>4e9c929b-e22c-4ac3-b3ea-3721b527d7b4</code>. This is not a mainnet payment. <code>GET /api/preview</code> is a redacted sample: exact prices and <code>sourcePassage</code> are omitted.</p>
  <p>Every quote row carries <code>sourcePassage</code> (verbatim provider passage, GraphQL field reference, or a clearly labeled <code>curated-snapshot</code> summary), <code>sourcePassageKind</code> (<code>provider-page</code>, <code>live-api-field</code>, <code>curated-snapshot</code>, or <code>redacted</code>), and <code>snapshotHash</code> (<code>snapshotHashAlgorithm: "sha256"</code>). Canonical hash input (UTF-8, <code>|</code>-separated in exact order, where <code>priceCents</code> is rounded integer cents): <code>provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage</code>. Anyone can recompute the lowercase hex SHA-256 of this string and verify the quote snapshot. Gateway-refreshed rows also carry <code>evidenceId</code> and <code>requestId</code> when present.</p>
  <p>Snapshot refresh: Lambda H100 SXM and Vast.ai typical H100 rates can be refreshed periodically through the configured research gateway, or on demand with <code>POST /admin/refresh-snapshot</code> (requires <code>x-admin-token</code> or <code>Authorization: Bearer</code>). Refreshed rows have <code>sourceType</code> <code>gateway-evidence</code> and include gateway <code>evidenceId</code>/<code>requestId</code> plus content <code>checkedAt</code>; failed or unrefreshed sources keep prior or curated rows. <code>GET /api/accuracy</code> reports label accuracy and the two independent inference passes.</p>
</main>
</body>
</html>"#;

struct AppState {
    cfg: X402Config,
    http_client: reqwest::Client,
    store: ReceiptStore,
    gateway_cfg: Arc<gateway::GatewayConfig>,
    snapshot_store: gateway::SnapshotStore,
}

#[derive(Debug, Clone, PartialEq)]
struct QuoteParams {
    gpu: String,
    hours: u64,
    variant: String,
    billing: String,
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(4020);

    let cfg = X402Config::from_env();
    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .expect("failed to build HTTP client");

    let gateway_cfg = Arc::new(gateway::GatewayConfig::from_env());
    let snapshot_store = gateway::SnapshotStore::new(gateway_cfg.snapshot_file.clone());

    if gateway_cfg.configured() {
        if gateway_cfg.refresh_interval_secs > 0 {
            let bg_cfg = gateway_cfg.clone();
            let bg_store = snapshot_store.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let client = reqwest::Client::new();
                loop {
                    let report =
                        gateway::refresh_once(&bg_cfg, &bg_store, &client).await;
                    let summary = report
                        .attempts
                        .iter()
                        .map(|a| {
                            let status = if a.ok {
                                "ok".to_string()
                            } else {
                                a.error.clone().unwrap_or_else(|| "error".to_string())
                            };
                            format!("{}={status}", a.provider)
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    println!(
                        "snapshot refresh: ok={} updatedRows={} ({summary})",
                        report.ok, report.updated_rows
                    );
                    tokio::time::sleep(Duration::from_secs(
                        bg_cfg.refresh_interval_secs,
                    ))
                    .await;
                }
            });
        } else {
            println!("Research gateway snapshot periodic refresh disabled (interval 0)");
        }
    } else {
        println!("Research gateway not configured; snapshot background refresh disabled");
    }

    let state = Arc::new(AppState {
        cfg,
        http_client,
        store: ReceiptStore::from_env(),
        gateway_cfg,
        snapshot_store,
    });

    let app = Router::new()
        .route("/", get(landing))
        .route("/health", get(health))
        .route("/api/preview", get(preview))
        .route("/api/replay", get(replay))
        .route("/api/quote", get(quote))
        .route("/receipts", get(receipts_list))
        .route("/openapi.json", get(openapi))
        .route("/docs", get(docs))
        .route("/status", get(status))
        .route("/api/accuracy", get(accuracy))
        .route("/admin/refresh-snapshot", post(refresh_snapshot_admin))
        .fallback(not_found)
        .layer(middleware::from_fn(security_headers))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .expect("failed to bind port");
    println!("RackCite listening on http://0.0.0.0:{port}");
    if let Err(err) = axum::serve(listener, app).await {
        eprintln!("server error: {err}");
        std::process::exit(1);
    }
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(
        "referrer-policy",
        HeaderValue::from_static("no-referrer"),
    );
    resp
}

async fn landing() -> Html<&'static str> {
    Html(LANDING_HTML)
}

async fn docs() -> Html<&'static str> {
    Html(DOCS_HTML)
}

async fn health() -> impl IntoResponse {
    Json(json!({"ok": true, "service": "rackcite"}))
}

async fn combined_status_json(
    gateway_cfg: &gateway::GatewayConfig,
    snapshot_store: &gateway::SnapshotStore,
) -> Value {
    let mut body = perks::status_json();
    if let Value::Object(ref mut map) = body {
        map.insert("inference".to_string(), inference::status_json());
        map.insert("analytics".to_string(), analytics::status_json());
        map.insert(
            "researchGateway".to_string(),
            gateway::status_json(gateway_cfg, snapshot_store).await,
        );
    }
    body
}

async fn status(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(combined_status_json(&state.gateway_cfg, &state.snapshot_store).await)
}

async fn accuracy() -> impl IntoResponse {
    Json(inference::accuracy_report())
}

async fn refresh_snapshot_admin(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let provided = headers
        .get("x-admin-token")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| {
                    let (scheme, token) = s.split_once(' ')?;
                    if scheme.eq_ignore_ascii_case("Bearer") {
                        Some(token.trim().to_string())
                    } else {
                        None
                    }
                })
        });

    match gateway::admin_authorized(
        state.gateway_cfg.admin_token.as_deref(),
        provided.as_deref(),
    ) {
        gateway::AdminAuth::NotConfigured => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "admin_not_configured"})),
        )
            .into_response(),
        gateway::AdminAuth::Unauthorized => (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "unauthorized"})),
        )
            .into_response(),
        gateway::AdminAuth::Ok => {
            let report = gateway::refresh_once(
                &state.gateway_cfg,
                &state.snapshot_store,
                &state.http_client,
            )
            .await;
            Json(report).into_response()
        }
    }
}

async fn openapi() -> impl IntoResponse {
    Json(build_openapi())
}

async fn not_found() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": "not_found", "message": "Route not found"})),
    )
}

async fn preview(RawQuery(raw_query): RawQuery) -> Response {
    let params = match parse_quote_params(raw_query.as_deref()) {
        Ok(p) => p,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_parameters", "message": msg})),
            )
                .into_response();
        }
    };
    analytics::capture("quote_preview", json!({"$lib": "rackcite-rust"}));
    Json(preview_json(&rfc3339_now(), &params)).into_response()
}

async fn replay() -> impl IntoResponse {
    Json(compare::replay_example())
}

fn preview_json(now: &str, params: &QuoteParams) -> Value {
    let samples = [
        "sample-provider-a (redacted)",
        "sample-provider-b (redacted)",
    ];
    let quotes: Vec<Value> = samples
        .iter()
        .map(|provider| {
            // Redacted-sample canonical hash: priceCents = 0 and empty URL/passage
            // placeholders match the null sourceUrl / sourcePassage fields below.
            let hash = compare::snapshot_hash(
                provider,
                &params.gpu,
                &params.variant,
                &params.billing,
                0,
                "",
                now,
                "curated",
                "redacted",
                "",
            );
            json!({
                "provider": provider,
                "pricePerHourUsd": null,
                "totalUsd": null,
                "sourceUrl": null,
                "checkedAt": now,
                "sourceType": "curated",
                "sourcePassage": null,
                "sourcePassageKind": "redacted",
                "snapshotHash": hash,
                "snapshotHashAlgorithm": "sha256",
                "comparable": true,
                "redacted": true,
            })
        })
        .collect();

    json!({
        "redacted": true,
        "gpu": params.gpu,
        "hours": params.hours,
        "variant": params.variant,
        "billing": params.billing,
        "generatedAt": now,
        "quotes": quotes,
        "cheapestProvider": null,
        "savingsVsMostExpensiveUsd": null,
        "notes": [
            "Redacted free preview: exact prices, rankings, passages, and provider source URLs are omitted.",
            "See the free GET /api/replay example with exact sourcePassage passages and verifiable snapshotHash hashes (no payment required).",
            "Unlock full sourced comparable quotes with sourcePassage and snapshotHash for 0.02 USDC (20000 atomic units) on eip155:143 via GET /api/quote using x402 v2."
        ],
    })
}

async fn receipts_list(State(state): State<Arc<AppState>>) -> Response {
    match state.store.list().await {
        Ok(receipts) => Json(json!({ "receipts": receipts })).into_response(),
        Err(err) => {
            eprintln!("failed to read receipts: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "receipts_unavailable", "message": "Unable to read receipts store"})),
            )
                .into_response()
        }
    }
}

fn payment_required_response(challenge: Value) -> Response {
    let encoded = encode_base64_json(&challenge);
    let mut resp = (StatusCode::PAYMENT_REQUIRED, Json(challenge)).into_response();
    if let Ok(val) = HeaderValue::from_str(&encoded) {
        resp.headers_mut()
            .insert(HeaderName::from_static("payment-required"), val);
    }
    resp
}

async fn quote(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    uri: Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    let params = match parse_quote_params(raw_query.as_deref()) {
        Ok(p) => p,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_parameters", "message": msg})),
            )
                .into_response();
        }
    };

    let host = headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| *s == "https" || *s == "http")
        .unwrap_or("http");
    let path_and_query = uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/api/quote");
    let resource_url = format!("{proto}://{host}{path_and_query}");

    let challenge = state.cfg.challenge(&resource_url, "Payment required");
    let requirements = state.cfg.payment_requirements();

    let signature_header = headers
        .get("payment-signature")
        .and_then(|v| v.to_str().ok());
    let Some(signature_header) = signature_header else {
        analytics::capture("quote_challenge_402", json!({"gpu": params.gpu, "variant": params.variant, "billing": params.billing, "hours": params.hours}));
        return payment_required_response(challenge);
    };

    let payment_payload = match x402::decode_payment_signature(signature_header) {
        Ok(p) => p,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_payment_signature", "message": msg})),
            )
                .into_response();
        }
    };

    let facilitator = Facilitator::new(state.http_client.clone(), &state.cfg.facilitator_url);

    // Step 1: verify via facilitator. Fail closed on any error or rejection.
    let verify_result = match facilitator.verify(&payment_payload, &requirements).await {
        Ok(v) => v,
        Err(err) => {
            eprintln!("facilitator verify error: {err}");
            let denied = state.cfg.challenge(
                &resource_url,
                "Payment verification unavailable; payment required",
            );
            return payment_required_response(denied);
        }
    };
    if !x402::verify_succeeded(&verify_result) {
        let reason = x402::verify_failure_reason(&verify_result);
        let denied = state.cfg.challenge(&resource_url, &reason);
        return payment_required_response(denied);
    }

    // Compute comparison before settling so a failure never charges without data.
    let comparison =
        crate::compare::compare_quotes(&params.gpu, params.hours, &params.variant, &params.billing)
            .await;

    // Record a recoverable attempt before settling: a facilitator timeout does
    // not prove payment failed, so the attempt stays on record for reconciliation.
    let attempt_id = new_receipt_id();
    let attempt = Receipt {
        id: attempt_id.clone(),
        tx_hash: String::new(),
        payer: x402::extract_payer(&verify_result, &verify_result, &payment_payload),
        amount: state.cfg.price_atomic.clone(),
        network: NETWORK.to_string(),
        asset: USDC_ASSET.to_string(),
        resource: resource_url.clone(),
        settled_at: rfc3339_now(),
        status: "settlement_attempted".to_string(),
    };
    if let Err(err) = state.store.add(attempt).await {
        eprintln!("failed to record settlement attempt {attempt_id}: {err}");
    }

    // Step 2: settle via facilitator. Fail closed on any error or non-success.
    let settle_result = match facilitator.settle(&payment_payload, &requirements).await {
        Ok(v) => v,
        Err(err) => {
            eprintln!("facilitator settle error: {err}");
            let unknown = Receipt {
                id: new_receipt_id(),
                tx_hash: String::new(),
                payer: x402::extract_payer(&verify_result, &verify_result, &payment_payload),
                amount: state.cfg.price_atomic.clone(),
                network: NETWORK.to_string(),
                asset: USDC_ASSET.to_string(),
                resource: resource_url.clone(),
                settled_at: rfc3339_now(),
                status: format!("settlement_unknown:{attempt_id}"),
            };
            let _ = state.store.add(unknown).await;
            let denied = state.cfg.challenge(
                &resource_url,
                &format!("Settlement outcome unknown; attempt {attempt_id} recorded for reconciliation, do not pay again before checking /receipts"),
            );
            return payment_required_response(denied);
        }
    };
    if !x402::settle_succeeded(&settle_result) {
        let reason = x402::settle_failure_reason(&settle_result);
        let tx = settle_result["transaction"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !tx.is_empty() || reason.contains("pending") {
            let pending = Receipt {
                id: new_receipt_id(),
                tx_hash: tx,
                payer: x402::extract_payer(&settle_result, &verify_result, &payment_payload),
                amount: state.cfg.price_atomic.clone(),
                network: NETWORK.to_string(),
                asset: USDC_ASSET.to_string(),
                resource: resource_url.clone(),
                settled_at: rfc3339_now(),
                status: format!("settlement_pending:{attempt_id}"),
            };
            let _ = state.store.add(pending).await;
        }
        let denied = state.cfg.challenge(&resource_url, &reason);
        return payment_required_response(denied);
    }

    let tx_hash = settle_result["transaction"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let receipt = Receipt {
        id: new_receipt_id(),
        tx_hash,
        payer: x402::extract_payer(&settle_result, &verify_result, &payment_payload),
        amount: state.cfg.price_atomic.clone(),
        network: NETWORK.to_string(),
        asset: USDC_ASSET.to_string(),
        resource: resource_url,
        settled_at: rfc3339_now(),
        status: "settled".to_string(),
    };

    if let Err(err) = state.store.add(receipt.clone()).await {
        // Settlement already succeeded on-chain; still deliver paid data to the payer.
        eprintln!("failed to persist receipt {}: {err}", receipt.id);
    }

    let mut body = match comparison {
        Value::Object(map) => Value::Object(map),
        other => json!({ "comparison": other }),
    };
    if let Value::Object(ref mut map) = body {
        map.insert(
            "receipt".to_string(),
            serde_json::to_value(&receipt).unwrap_or(Value::Null),
        );
    }

    let encoded_settle = encode_base64_json(&settle_result);
    let mut resp = (StatusCode::OK, Json(body)).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Ok(val) = HeaderValue::from_str(&encoded_settle) {
        resp.headers_mut()
            .insert(HeaderName::from_static("payment-response"), val);
    }
    resp
}

fn parse_quote_params(raw_query: Option<&str>) -> Result<QuoteParams, String> {
    let mut found: HashMap<String, String> = HashMap::new();
    if let Some(q) = raw_query {
        for pair in q.split('&').filter(|p| !p.is_empty()) {
            let (raw_key, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
            let key = form_decode(raw_key);
            if !matches!(key.as_str(), "gpu" | "hours" | "variant" | "billing") {
                continue;
            }
            if found.contains_key(&key) {
                return Err(format!("Parameter '{key}' must be specified at most once"));
            }
            found.insert(key, form_decode(raw_val));
        }
    }

    let gpu_raw = found.get("gpu").map(String::as_str).unwrap_or("H100");
    let gpu = if gpu_raw.eq_ignore_ascii_case("H100") {
        "H100".to_string()
    } else {
        return Err("Parameter 'gpu' must be one of: H100".to_string());
    };

    let hours = match found.get("hours") {
        None => 168,
        Some(s) => {
            if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
                return Err("Parameter 'hours' must be an integer between 1 and 8760".to_string());
            }
            let n: u64 = s.parse().map_err(|_| {
                "Parameter 'hours' must be an integer between 1 and 8760".to_string()
            })?;
            if !(1..=8760).contains(&n) {
                return Err("Parameter 'hours' must be an integer between 1 and 8760".to_string());
            }
            n
        }
    };

    let variant_raw = found.get("variant").map(String::as_str).unwrap_or("SXM");
    let variant = if variant_raw.eq_ignore_ascii_case("SXM") {
        "SXM".to_string()
    } else if variant_raw.eq_ignore_ascii_case("PCIe") {
        "PCIe".to_string()
    } else {
        return Err("Parameter 'variant' must be one of: SXM, PCIe".to_string());
    };

    let billing_raw = found
        .get("billing")
        .map(String::as_str)
        .unwrap_or("on-demand")
        .to_ascii_lowercase();
    // Only on-demand rows exist in the curated/live data today. Accepting
    // spot/reserved would settle payment for an empty comparison, so reject
    // them up front until comparable spot/reserved rows are sourced.
    let billing = match billing_raw.as_str() {
        "on-demand" => billing_raw,
        _ => {
            return Err(
                "Parameter 'billing' must be on-demand (spot/reserved quotes are not sourced yet)"
                    .to_string(),
            )
        }
    };

    Ok(QuoteParams {
        gpu,
        hours,
        variant,
        billing,
    })
}

fn form_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push(((hi << 4) | lo) as u8);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn build_openapi() -> Value {
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "RackCite API",
            "version": "1.0.0",
            "description": "Sourced, comparable H100 GPU rental quotes paid via x402 (0.02 USDC on Monad mainnet eip155:143).",
        },
        "paths": {
            "/": { "get": { "summary": "Landing page", "responses": { "200": { "description": "HTML landing page" } } } },
            "/health": { "get": { "summary": "Health check", "responses": { "200": { "description": "Healthy" } } } },
            "/api/preview": { "get": { "summary": "Free redacted sample comparison", "description": "Redacted sample with no exact prices or passages: rows have sourcePassage: null, sourcePassageKind: \"redacted\", snapshotHash (SHA-256 over redacted sample fields with priceCents 0), and snapshotHashAlgorithm: \"sha256\".", "responses": { "200": { "description": "Redacted sample with sourcePassage null and redacted snapshotHash (no exact prices)" } } } },
            "/api/replay": { "get": { "summary": "Free deterministic replay example with exact passages and hashes", "description": "RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price. Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52. Free fixed example comparison (no payment) with exact sourcePassage, sourcePassageKind, snapshotHash, snapshotHashAlgorithm and rejectedQuotes rows, plus wedge/verdict/proof links (live replay, unpaid mainnet 402 quote challenge with no mainnet payment claimed, receipts, and a testnet-only settlement on eip155:10143).", "responses": { "200": { "description": "Deterministic example comparison with exact passages and verifiable SHA-256 snapshot hashes" } } } },
            "/api/quote": {
                "get": {
                    "summary": "Comparable sourced H100 quote comparison (x402 v2 paid)",
                    "description": "Current sourced comparison; each accepted and rejected row includes sourcePassage, sourcePassageKind, snapshotHash (SHA-256 of provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage) and snapshotHashAlgorithm.",
                    "parameters": [
                        { "name": "gpu", "in": "query", "schema": { "type": "string", "enum": ["H100"], "default": "H100" } },
                        { "name": "hours", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 8760, "default": 168 } },
                        { "name": "variant", "in": "query", "schema": { "type": "string", "enum": ["SXM", "PCIe"], "default": "SXM" } },
                        { "name": "billing", "in": "query", "schema": { "type": "string", "enum": ["on-demand"], "default": "on-demand" } },
                    ],
                    "responses": {
                        "200": {
                            "description": "Paid comparison with sourcePassage, snapshotHash and settlement receipt",
                            "headers": { "PAYMENT-RESPONSE": { "description": "Base64-encoded x402 settle result", "schema": { "type": "string" } } },
                        },
                        "400": { "description": "Invalid query parameters or malformed PAYMENT-SIGNATURE" },
                        "402": {
                            "description": "x402 payment required (or payment failed verification/settlement; fails closed)",
                            "headers": { "PAYMENT-REQUIRED": { "description": "Base64-encoded payment requirements", "schema": { "type": "string" } } },
                        },
                    },
                },
            },
            "/receipts": {
                "get": {
                    "summary": "Public settled receipt list",
                    "responses": { "200": { "description": "Settled receipts", "content": { "application/json": { "schema": { "type": "object", "properties": { "receipts": { "type": "array", "items": { "$ref": "#/components/schemas/Receipt" } } } } } } } },
                },
            },
            "/openapi.json": { "get": { "summary": "OpenAPI specification", "responses": { "200": { "description": "OpenAPI 3.1 document" } } } },
            "/docs": { "get": { "summary": "Human-readable API docs", "responses": { "200": { "description": "HTML documentation" } } } },
            "/status": { "get": { "summary": "Integration, RPC perk, inference, and research-gateway snapshot status", "responses": { "200": { "description": "Honest status from environment configuration (no secrets)" } } } },
            "/api/accuracy": { "get": { "summary": "Label extraction accuracy report (deterministic baseline plus unmeasured model status)", "responses": { "200": { "description": "Baseline metrics and pending-approval/configured model status" } } } },
            "/admin/refresh-snapshot": {
                "post": {
                    "summary": "Manually refresh Lambda and Vast.ai snapshot rows via the research gateway (fail-soft)",
                    "parameters": [
                        { "name": "x-admin-token", "in": "header", "required": false, "schema": { "type": "string" }, "description": "Admin token (or Authorization: Bearer <token>). Required when SNAPSHOT_ADMIN_TOKEN is set." }
                    ],
                    "responses": {
                        "200": { "description": "Refresh report {ok, updatedRows, attempts}; per-source attempts report ok:false on failure" },
                        "401": { "description": "Wrong or missing admin token" },
                        "503": { "description": "SNAPSHOT_ADMIN_TOKEN is not configured" }
                    }
                }
            },
        },
        "components": {
            "schemas": {
                "Quote": {
                    "type": "object",
                    "properties": {
                        "provider": { "type": "string" },
                        "pricePerHourUsd": { "type": "number" },
                        "totalUsd": { "type": "number" },
                        "sourceUrl": { "type": "string" },
                        "checkedAt": { "type": "string" },
                        "sourceType": { "type": "string" },
                        "sourcePassage": { "type": ["string", "null"] },
                        "sourcePassageKind": { "type": "string" },
                        "snapshotHash": { "type": "string" },
                        "snapshotHashAlgorithm": { "type": "string" },
                        "evidenceId": { "type": ["string", "null"], "description": "Research-gateway evidence id when refreshed via gateway" },
                        "requestId": { "type": ["string", "null"], "description": "Research-gateway request id when refreshed via gateway" }
                    }
                },
                "Receipt": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "txHash": { "type": "string" },
                        "payer": { "type": ["string", "null"] },
                        "amount": { "type": "string", "example": DEFAULT_PRICE_ATOMIC },
                        "network": { "type": "string", "example": NETWORK },
                        "asset": { "type": "string", "example": USDC_ASSET },
                        "resource": { "type": "string" },
                        "settledAt": { "type": "string", "format": "date-time" },
                    },
                    "required": ["id", "txHash", "payer", "amount", "network", "asset", "resource", "settledAt"],
                },
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_params_defaults_and_validation() {
        let default = parse_quote_params(None).unwrap();
        assert_eq!(
            default,
            QuoteParams {
                gpu: "H100".to_string(),
                hours: 168,
                variant: "SXM".to_string(),
                billing: "on-demand".to_string(),
            }
        );

        let custom =
            parse_quote_params(Some("gpu=h100&hours=24&variant=pcie&billing=on-demand")).unwrap();
        assert_eq!(custom.variant, "PCIe");
        assert_eq!(custom.hours, 24);
        assert_eq!(custom.billing, "on-demand");
        // spot/reserved have no sourced comparable rows yet: reject before payment
        assert!(parse_quote_params(Some("billing=spot")).is_err());
        assert!(parse_quote_params(Some("billing=reserved")).is_err());

        assert!(parse_quote_params(Some("gpu=A100")).is_err());
        assert!(parse_quote_params(Some("hours=0")).is_err());
        assert!(parse_quote_params(Some("hours=9000")).is_err());
        assert!(parse_quote_params(Some("hours=abc")).is_err());
        assert!(parse_quote_params(Some("variant=unknown")).is_err());
        assert!(parse_quote_params(Some("billing=yearly")).is_err());
        assert!(parse_quote_params(Some("hours=1&hours=2")).is_err());
    }

    #[test]
    fn preview_json_redacts_prices_and_passages_but_includes_hashes() {
        let out = preview_json(
            "2026-12-24T00:00:00Z",
            &QuoteParams {
                gpu: "H100".to_string(),
                hours: 168,
                variant: "SXM".to_string(),
                billing: "on-demand".to_string(),
            },
        );
        let rows = out["quotes"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert!(row["sourcePassage"].is_null());
            assert_eq!(row["sourcePassageKind"], "redacted");
            assert_eq!(row["snapshotHashAlgorithm"], "sha256");
            assert_eq!(row["comparable"], true);
            let hash = row["snapshotHash"].as_str().unwrap();
            assert_eq!(hash.len(), 64);
            assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
            let expected = compare::snapshot_hash(
                row["provider"].as_str().unwrap(),
                out["gpu"].as_str().unwrap(),
                out["variant"].as_str().unwrap(),
                out["billing"].as_str().unwrap(),
                0,
                "",
                row["checkedAt"].as_str().unwrap(),
                row["sourceType"].as_str().unwrap(),
                row["sourcePassageKind"].as_str().unwrap(),
                "",
            );
            assert_eq!(hash, expected);
        }

        let serialized = serde_json::to_string(&out).unwrap();
        assert!(!serialized.contains("3.84"));
        assert!(!serialized.contains("4.39"));
        assert!(out["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("GET /api/replay")));
    }

    #[test]
    fn openapi_and_docs_describe_replay_and_hashes() {
        let spec = build_openapi();
        assert!(spec["paths"]["/api/replay"]["get"].is_object());
        let replay_desc = spec["paths"]["/api/replay"]["get"]["description"]
            .as_str()
            .unwrap();
        assert!(replay_desc.starts_with(
            "RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price. Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52."
        ));
        assert!(DOCS_HTML
            .contains("0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c"));
        assert!(DOCS_HTML.contains("This is not a mainnet payment."));
        assert!(DOCS_HTML.contains("https://rackcite.sieralabs.com/receipts"));
        assert!(spec["paths"]["/api/preview"]["get"]["description"]
            .as_str()
            .unwrap()
            .contains("sourcePassage"));
        assert!(spec["paths"]["/api/quote"]["get"]["description"]
            .as_str()
            .unwrap()
            .contains("snapshotHash"));
        assert!(DOCS_HTML.contains("/api/replay"));
        assert!(DOCS_HTML.contains("priceCents"));
    }

    #[tokio::test]
    async fn status_extends_perks_without_changing_existing_keys() {
        let cfg = gateway::GatewayConfig::from_env();
        let store = gateway::SnapshotStore::new(
            std::env::temp_dir().join(format!("rackcite-status-test-{}.json", std::process::id())),
        );
        let body = combined_status_json(&cfg, &store).await;
        for key in ["quicknode", "alchemy", "chainstack", "fortytwo", "zai"] {
            assert_eq!(body[key], perks::status_json()[key]);
        }
        assert_eq!(body["inference"]["accuracyEndpoint"], "/api/accuracy");
        assert_eq!(body["inference"]["fallback"], false);
        assert!(body["researchGateway"]["gatewayUrl"].is_string());
        let spec = build_openapi();
        for path in ["/api/replay", "/api/accuracy", "/admin/refresh-snapshot"] {
            assert!(spec["paths"][path].is_object(), "missing OpenAPI path {path}");
        }
        for field in ["sourcePassage", "snapshotHash", "evidenceId", "requestId"] {
            assert!(spec["components"]["schemas"]["Quote"]["properties"][field].is_object());
        }
    }
}
