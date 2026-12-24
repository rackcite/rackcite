mod compare;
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
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use receipts::{new_receipt_id, Receipt, ReceiptStore};
use x402::{
    encode_base64_json, rfc3339_now, Facilitator, X402Config, DEFAULT_PRICE_ATOMIC, NETWORK, USDC_ASSET,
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
    <li><a href="/receipts">GET /receipts</a> — public settled receipts</li>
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
  <p>Parameters: <code>gpu</code> (H100, default H100), <code>hours</code> (integer 1..=8760, default 168), <code>variant</code> (SXM or PCIe, default SXM), <code>billing</code> (on-demand, spot, or reserved; default on-demand).</p>
  <ol>
    <li>Unpaid requests receive HTTP 402 with a base64 <code>PAYMENT-REQUIRED</code> header and a matching x402 v2 JSON body (scheme <code>exact</code>, network <code>eip155:143</code>, amount <code>20000</code> atomic USDC).</li>
    <li>Sign the payment requirements with an EIP-712 wallet supporting USDC (name <code>USDC</code>, version <code>2</code>) and retry with header <code>PAYMENT-SIGNATURE: base64(JSON.stringify(paymentPayload))</code>.</li>
    <li>The server verifies and settles via the configured x402 facilitator. It fails closed: on any verify or settle failure you get another 402 and no quote data.</li>
    <li>On success, the response body is the comparison JSON plus a <code>receipt</code> object, and the base64 <code>PAYMENT-RESPONSE</code> header carries the facilitator settle result.</li>
  </ol>
  <p>Only comparable quotes (same variant and billing model, with a source URL and check time) are ranked. Non-comparable listings are listed under <code>notes</code>, never mixed into the ranking.</p>
</main>
</body>
</html>"#;

struct AppState {
    cfg: X402Config,
    http_client: reqwest::Client,
    store: ReceiptStore,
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

    let state = Arc::new(AppState {
        cfg,
        http_client,
        store: ReceiptStore::from_env(),
    });

    let app = Router::new()
        .route("/", get(landing))
        .route("/health", get(health))
        .route("/api/preview", get(preview))
        .route("/api/quote", get(quote))
        .route("/receipts", get(receipts_list))
        .route("/openapi.json", get(openapi))
        .route("/docs", get(docs))
        .route("/status", get(status))
        .fallback(not_found)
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

async fn landing() -> Html<&'static str> {
    Html(LANDING_HTML)
}

async fn docs() -> Html<&'static str> {
    Html(DOCS_HTML)
}

async fn health() -> impl IntoResponse {
    Json(json!({"ok": true, "service": "rackcite"}))
}

async fn status() -> impl IntoResponse {
    Json(perks::status_json())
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

async fn preview() -> impl IntoResponse {
    let now = rfc3339_now();
    Json(json!({
        "redacted": true,
        "gpu": "H100",
        "hours": 168,
        "variant": "SXM",
        "billing": "on-demand",
        "generatedAt": now,
        "quotes": [
            {
                "provider": "sample-provider-a (redacted)",
                "pricePerHourUsd": null,
                "totalUsd": null,
                "sourceUrl": null,
                "checkedAt": now,
                "sourceType": "curated",
                "redacted": true,
            },
            {
                "provider": "sample-provider-b (redacted)",
                "pricePerHourUsd": null,
                "totalUsd": null,
                "sourceUrl": null,
                "checkedAt": now,
                "sourceType": "curated",
                "redacted": true,
            },
        ],
        "cheapestProvider": null,
        "savingsVsMostExpensiveUsd": null,
        "notes": [
            "Redacted free preview: exact prices, rankings, and provider source URLs are omitted.",
            "Unlock full sourced comparable quotes for 0.02 USDC (20000 atomic units) on eip155:143 via GET /api/quote using x402 v2."
        ],
    }))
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
        resp.headers_mut().insert(
            HeaderName::from_static("payment-required"),
            val,
        );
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

    let facilitator = Facilitator::new(
        state.http_client.clone(),
        &state.cfg.facilitator_url,
    );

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
    let comparison = crate::compare::compare_quotes(
        &params.gpu,
        params.hours,
        &params.variant,
        &params.billing,
    )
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
        let tx = settle_result["transaction"].as_str().unwrap_or_default().to_string();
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

    let tx_hash = settle_result["transaction"].as_str().unwrap_or_default().to_string();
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
    resp.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Ok(val) = HeaderValue::from_str(&encoded_settle) {
        resp.headers_mut().insert(
            HeaderName::from_static("payment-response"),
            val,
        );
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
            let n: u64 = s
                .parse()
                .map_err(|_| "Parameter 'hours' must be an integer between 1 and 8760".to_string())?;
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
    let billing = match billing_raw.as_str() {
        "on-demand" | "spot" | "reserved" => billing_raw,
        _ => return Err("Parameter 'billing' must be one of: on-demand, spot, reserved".to_string()),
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
            "/api/preview": { "get": { "summary": "Free redacted sample comparison", "responses": { "200": { "description": "Redacted sample with no exact prices" } } } },
            "/api/quote": {
                "get": {
                    "summary": "Comparable sourced H100 quote comparison (x402 v2 paid)",
                    "parameters": [
                        { "name": "gpu", "in": "query", "schema": { "type": "string", "enum": ["H100"], "default": "H100" } },
                        { "name": "hours", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 8760, "default": 168 } },
                        { "name": "variant", "in": "query", "schema": { "type": "string", "enum": ["SXM", "PCIe"], "default": "SXM" } },
                        { "name": "billing", "in": "query", "schema": { "type": "string", "enum": ["on-demand", "spot", "reserved"], "default": "on-demand" } },
                    ],
                    "responses": {
                        "200": {
                            "description": "Paid comparison with settlement receipt",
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
            "/status": { "get": { "summary": "Integration and RPC perk status", "responses": { "200": { "description": "Honest status from environment configuration" } } } },
        },
        "components": {
            "schemas": {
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

        let custom = parse_quote_params(Some("gpu=h100&hours=24&variant=pcie&billing=spot")).unwrap();
        assert_eq!(custom.variant, "PCIe");
        assert_eq!(custom.hours, 24);
        assert_eq!(custom.billing, "spot");

        assert!(parse_quote_params(Some("gpu=A100")).is_err());
        assert!(parse_quote_params(Some("hours=0")).is_err());
        assert!(parse_quote_params(Some("hours=9000")).is_err());
        assert!(parse_quote_params(Some("hours=abc")).is_err());
        assert!(parse_quote_params(Some("variant=unknown")).is_err());
        assert!(parse_quote_params(Some("billing=yearly")).is_err());
        assert!(parse_quote_params(Some("hours=1&hours=2")).is_err());
    }
}
