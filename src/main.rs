mod analytics;
mod catalog;
mod compare;
mod gateway;
mod inference;
mod perks;
mod receipts;
mod ui;
mod x402;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, RawQuery, State};
use axum::http::header::{
    HeaderName, HeaderValue, ACCEPT, CACHE_CONTROL, CONTENT_TYPE, HOST, VARY,
};
use axum::http::{StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use receipts::{new_receipt_id, Receipt, ReceiptStore};
use x402::{
    encode_base64_json, rfc3339_now, Facilitator, X402Config, DEFAULT_PRICE_ATOMIC, NETWORK,
    USDC_ASSET,
};

struct AppState {
    cfg: X402Config,
    http_client: reqwest::Client,
    store: ReceiptStore,
    gateway_cfg: Arc<gateway::GatewayConfig>,
    snapshot_store: gateway::SnapshotStore,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QuoteParams {
    pub(crate) gpu: String,
    pub(crate) hours: u64,
    pub(crate) variant: String,
    pub(crate) billing: String,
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
        .route("/dashboard", get(dashboard))
        .route("/partials/preview", get(preview_partial))
        .route("/perks", get(perks_page))
        .route("/health", get(health))
        .route("/api/preview", get(preview))
        .route("/api/replay", get(replay))
        .route("/api/catalog", get(api_catalog))
        .route("/api/quote", get(quote))
        .route("/receipts", get(receipts_list))
        .route("/api/receipts", get(receipts_json))
        .route("/openapi.json", get(openapi))
        .route("/docs", get(docs))
        .route("/status", get(status))
        .route("/api/accuracy", get(accuracy))
        .route("/assets/logo-mark.png", get(logo_mark_asset))
        .route("/assets/logo-owner.png", get(logo_owner_asset))
        .route("/assets/banner.jpg", get(banner_asset))
        .route("/assets/three.module.min.js", get(three_module_asset))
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

async fn landing(State(state): State<Arc<AppState>>) -> Html<String> {
    let snapshot = state.snapshot_store.load().await;
    Html(ui::landing_page(
        &compare::replay_example(),
        &snapshot.rows,
        &state.cfg.price_atomic,
    ))
}

async fn docs(State(state): State<Arc<AppState>>) -> Html<String> {
    Html(ui::docs_page(
        &inference::accuracy_report(),
        &state.cfg.price_atomic,
    ))
}

async fn dashboard(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let status = combined_status_json(&state.gateway_cfg, &state.snapshot_store).await;
    let (code, html) = ui::dashboard_page(
        raw_query.as_deref(),
        &rfc3339_now(),
        &status,
        &state.cfg.price_atomic,
    );
    (code, Html(html)).into_response()
}

async fn preview_partial(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let (code, html) = ui::preview_partial(
        raw_query.as_deref(),
        &rfc3339_now(),
        &state.cfg.price_atomic,
    );
    (code, Html(html)).into_response()
}

async fn perks_page(State(state): State<Arc<AppState>>) -> Html<String> {
    let status = combined_status_json(&state.gateway_cfg, &state.snapshot_store).await;
    let accuracy = inference::accuracy_report();
    Html(ui::perks_page(&status, &accuracy))
}

fn embedded_asset_response(bytes: &'static [u8], mime: &'static str) -> Response {
    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400, immutable"),
    );
    resp
}

async fn logo_mark_asset() -> Response {
    embedded_asset_response(ui::LOGO_MARK_PNG, "image/png")
}

async fn logo_owner_asset() -> Response {
    embedded_asset_response(ui::LOGO_OWNER_PNG, "image/png")
}

async fn banner_asset() -> Response {
    embedded_asset_response(ui::BANNER_JPG, "image/jpeg")
}

async fn three_module_asset() -> Response {
    embedded_asset_response(ui::THREE_MODULE_JS, "text/javascript; charset=utf-8")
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

pub(crate) fn catalog_json() -> Value {
    let curated = compare::load_curated_rows().unwrap_or_default();
    let gpus: Vec<Value> = catalog::gpu_list()
        .into_iter()
        .map(|gpu| {
            let variants: Vec<Value> = catalog::variants_for(gpu)
                .into_iter()
                .map(|v| {
                    let mut live_providers: Vec<&str> = Vec::new();
                    if v.runpod_id.is_some() {
                        live_providers.push("RunPod (Secure/Community where offered)");
                    }
                    if v.vast_name.is_some() {
                        live_providers.push("Vast.ai (cheapest verified listing)");
                    }
                    let mut curated_providers: Vec<String> = Vec::new();
                    for row in &curated {
                        if row.gpu == gpu
                            && row.variant == v.variant
                            && !curated_providers.contains(&row.provider)
                        {
                            curated_providers.push(row.provider.clone());
                        }
                    }
                    json!({
                        "variant": v.variant,
                        "memoryGb": v.memory_gb,
                        "liveProviders": live_providers,
                        "curatedProviders": curated_providers,
                    })
                })
                .collect();
            json!({ "gpu": gpu, "variants": variants })
        })
        .collect();
    let count = gpus.len();
    json!({
        "gpus": gpus,
        "count": count,
        "variantCount": catalog::CATALOG.len(),
        "notes": "liveProviders lists live API mappings only (RunPod Secure/Community are emitted only where RunPod offers that cloud for the model; Vast.ai requires a gpu_name mapping and a memory-matching verified listing). curatedProviders lists providers with a sourced snapshot row in data/quotes.json for that exact gpu+variant. Lambda is curated-snapshot only where present in data/quotes.json (H100 SXM/PCIe, B200 SXM, GH200 standard, A100 SXM-40GB/PCIe-40GB, A10 standard, RTXA6000 standard, QuadroRTX6000 standard), or gateway-refreshed for H100; models without Lambda curated rows and without live listings may return an empty quotes array rather than an invented price."
    })
}

async fn api_catalog() -> impl IntoResponse {
    Json(catalog_json())
}

pub(crate) fn preview_json(now: &str, params: &QuoteParams) -> Value {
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
            "Redacted free preview: the two sample rows illustrate the response shape only and are not actual providers, prices, or a provider count for this GPU. Exact prices, rankings, passages, and provider source URLs are omitted; see GET /api/catalog for live/curated provider coverage per gpu+variant.",
            "See the free GET /api/replay example with exact sourcePassage passages and verifiable snapshotHash hashes (no payment required).",
            "Unlock full sourced comparable quotes with sourcePassage and snapshotHash for 0.02 USDC (20000 atomic units) on eip155:143 via GET /api/quote using x402 v2."
        ],
    })
}

/// Pure content-negotiation decision for GET /receipts.
/// Explicit ?format=html / ?format=json win; otherwise HTML requires Accept to
/// contain text/html and not application/json. All other clients get JSON.
fn receipts_wants_html(raw_query: Option<&str>, accept: Option<&str>) -> bool {
    if let Some(q) = raw_query {
        for pair in q.split('&').filter(|p| !p.is_empty()) {
            let (raw_key, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
            if form_decode(raw_key) == "format" {
                let format = form_decode(raw_val);
                if format.eq_ignore_ascii_case("json") {
                    return false;
                }
                if format.eq_ignore_ascii_case("html") {
                    return true;
                }
            }
        }
    }
    accept
        .map(|value| {
            let lower = value.to_ascii_lowercase();
            lower.contains("text/html") && !lower.contains("application/json")
        })
        .unwrap_or(false)
}

async fn receipts_json_response(store: &ReceiptStore) -> Response {
    match store.list().await {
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

async fn receipts_list(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    headers: axum::http::HeaderMap,
) -> Response {
    let accept = headers.get(ACCEPT).and_then(|v| v.to_str().ok());
    let mut resp = if !receipts_wants_html(raw_query.as_deref(), accept) {
        receipts_json_response(&state.store).await
    } else {
        match state.store.list().await {
            Ok(receipts) => {
                Html(ui::receipts_page(&receipts, &state.cfg.price_atomic)).into_response()
            }
            Err(err) => {
                eprintln!("failed to read receipts: {err}");
                (StatusCode::INTERNAL_SERVER_ERROR, Html(ui::receipts_error_page()))
                    .into_response()
            }
        }
    };
    // Representation depends on Accept; keep shared caches from cross-serving
    // HTML to JSON clients (or vice versa). ?format= is part of the URL.
    resp.headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept"));
    resp
}

async fn receipts_json(State(state): State<Arc<AppState>>) -> Response {
    receipts_json_response(&state.store).await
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

pub(crate) fn parse_quote_params(raw_query: Option<&str>) -> Result<QuoteParams, String> {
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
    let Some(canonical_gpu) = catalog::lookup_gpu(gpu_raw) else {
        return Err(format!(
            "Parameter 'gpu' must be one of: {}",
            catalog::gpu_list().join(", ")
        ));
    };
    let gpu = canonical_gpu.to_string();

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

    let variants = catalog::variants_for(&gpu);
    let allowed_variants = variants
        .iter()
        .map(|v| v.variant)
        .collect::<Vec<_>>()
        .join(", ");
    let variant_entry = match found.get("variant") {
        Some(raw) => catalog::lookup_variant(&gpu, raw),
        None => catalog::default_variant(&gpu),
    };
    let Some(variant_entry) = variant_entry else {
        return Err(format!(
            "Parameter 'variant' is invalid for gpu={gpu}; allowed variants for {gpu} are: {allowed_variants}"
        ));
    };
    let variant = variant_entry.variant.to_string();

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

pub(crate) fn form_decode(input: &str) -> String {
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

fn quote_parameters_schema() -> Value {
    let gpus = catalog::gpu_list();
    let mut all_variants: Vec<&str> = Vec::new();
    for entry in catalog::CATALOG {
        if !all_variants.contains(&entry.variant) {
            all_variants.push(entry.variant);
        }
    }
    let per_gpu: Vec<String> = gpus
        .iter()
        .map(|g| {
            let list = catalog::variants_for(g)
                .into_iter()
                .map(|v| v.variant)
                .collect::<Vec<_>>()
                .join("/");
            format!("{g}: {list}")
        })
        .collect();
    let variant_desc = format!(
        "Must be valid for the selected gpu (case-insensitive, spaces/hyphens/underscores normalized). Default is the first catalog variant for that gpu (H100 -> SXM, A100 -> PCIe-80GB, RTX4090 -> standard). Per-GPU variants: {}",
        per_gpu.join("; ")
    );
    json!([
        { "name": "gpu", "in": "query", "description": "GPU model from the RackCite catalog (see GET /api/catalog). Case-insensitive; spaces, hyphens, and underscores are ignored.", "schema": { "type": "string", "enum": gpus, "default": "H100" } },
        { "name": "hours", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 8760, "default": 168 } },
        { "name": "variant", "in": "query", "description": variant_desc, "schema": { "type": "string", "enum": all_variants, "default": "SXM" } },
        { "name": "billing", "in": "query", "schema": { "type": "string", "enum": ["on-demand"], "default": "on-demand" } }
    ])
}

fn receipts_json_content() -> Value {
    json!({
        "application/json": {
            "schema": {
                "type": "object",
                "properties": {
                    "receipts": { "type": "array", "items": { "$ref": "#/components/schemas/Receipt" } }
                },
                "required": ["receipts"]
            }
        }
    })
}

fn html_response(description: &str) -> Value {
    json!({
        "description": description,
        "content": { "text/html": { "schema": { "type": "string" } } }
    })
}

fn html_asset_response(mime: &str) -> Value {
    json!({
        "200": {
            "description": "Embedded asset",
            "headers": {
                "Cache-Control": { "description": "Public immutable caching", "schema": { "type": "string" } }
            },
            "content": { mime: { "schema": { "type": "string", "format": "binary" } } }
        }
    })
}

fn build_openapi() -> Value {
    let error_content = json!({
        "application/json": { "schema": { "$ref": "#/components/schemas/Error" } }
    });
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "RackCite API",
            "version": "1.0.0",
            "description": "Sourced, comparable GPU rental quotes across a multi-model catalog (H100, H200, B200, A100, RTX 4090 and more) paid via x402 (0.02 USDC on Monad mainnet eip155:143), plus server-rendered HTML UI routes.",
        },
        "paths": {
            "/": {
                "get": {
                    "summary": "Landing page with replay verdict and comparable/rejected tables",
                    "responses": { "200": html_response("HTML landing page") }
                }
            },
            "/dashboard": {
                "get": {
                    "summary": "Server-rendered redacted preview console",
                    "description": "Form GET target. Renders the redacted preview fragment or, on invalid parameters, a friendly rendered error panel with HTTP 400.",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": html_response("HTML dashboard with redacted preview result"),
                        "400": html_response("HTML dashboard with rendered invalid_parameters error panel")
                    }
                }
            },
            "/partials/preview": {
                "get": {
                    "summary": "HTML fragment of the redacted preview result",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": html_response("HTML fragment of redacted preview rows and paid panel"),
                        "400": html_response("HTML error fragment with invalid_parameters message")
                    }
                }
            },
            "/perks": {
                "get": {
                    "summary": "Perks, RPC, inference, analytics, and research-gateway status page",
                    "responses": { "200": html_response("HTML perk status cards using combined_status_json values") }
                }
            },
            "/health": { "get": { "summary": "Health check", "responses": { "200": { "description": "Healthy" } } } },
            "/api/preview": {
                "get": {
                    "summary": "Free redacted sample comparison",
                    "description": "Redacted sample with no exact prices or passages: rows have sourcePassage: null, sourcePassageKind: \"redacted\", snapshotHash (SHA-256 over redacted sample fields with priceCents 0), and snapshotHashAlgorithm: \"sha256\".",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": { "description": "Redacted sample with sourcePassage null and redacted snapshotHash (no exact prices)" },
                        "400": { "description": "Invalid query parameters", "content": error_content }
                    }
                }
            },
            "/api/replay": { "get": { "summary": "Free deterministic replay example with exact passages and hashes", "description": "RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price. Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52. Free fixed example comparison (no payment) with exact sourcePassage, sourcePassageKind, snapshotHash, snapshotHashAlgorithm and rejectedQuotes rows, plus wedge/verdict/proof links (live replay, unpaid mainnet 402 quote challenge with no mainnet payment claimed, receipts, and a testnet-only settlement on eip155:10143).", "responses": { "200": { "description": "Deterministic example comparison with exact passages and verifiable SHA-256 snapshot hashes" } } } },
            "/api/catalog": {
                "get": {
                    "summary": "Free GPU and variant catalog with live-provider mappings",
                    "description": "Returns {gpus:[{gpu, variants:[{variant, memoryGb, liveProviders, curatedProviders}]}], count, variantCount, notes} for all catalog GPUs and variants. liveProviders lists live RunPod/Vast.ai API mappings; curatedProviders lists sourced snapshot providers for that exact gpu+variant; Lambda rows are curated snapshots (or gateway-refreshed for H100).",
                    "responses": { "200": { "description": "GPU catalog JSON with variants, memoryGb, and mapped live providers" } }
                }
            },
            "/api/quote": {
                "get": {
                    "summary": "Comparable sourced GPU quote comparison (x402 v2 paid)",
                    "description": "Current sourced comparison for any catalog gpu/variant (live RunPod Secure/Community gated by cloud flags, live Vast.ai cheapest verified RAM-matched listing, Lambda curated snapshots, and gateway evidence where refreshed). Each accepted and rejected row includes sourcePassage, sourcePassageKind, snapshotHash (SHA-256 of provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage) and snapshotHashAlgorithm. Variants must belong to the selected gpu; default variant is per-GPU (H100 defaults to SXM).",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": {
                            "description": "Paid comparison with sourcePassage, snapshotHash and settlement receipt",
                            "headers": { "PAYMENT-RESPONSE": { "description": "Base64-encoded x402 settle result", "schema": { "type": "string" } } },
                        },
                        "400": { "description": "Invalid query parameters (invalid_parameters) or malformed PAYMENT-SIGNATURE (invalid_payment_signature)", "content": error_content },
                        "402": {
                            "description": "x402 payment required (or payment failed verification/settlement; fails closed)",
                            "headers": { "PAYMENT-REQUIRED": { "description": "Base64-encoded payment requirements", "schema": { "type": "string" } } },
                            "content": { "application/json": { "schema": { "type": "object", "required": ["x402Version", "error", "resource", "accepts"], "properties": { "x402Version": { "type": "integer" }, "error": { "type": "string" }, "resource": { "type": "object" }, "accepts": { "type": "array", "items": { "type": "object" } } } } } },
                        },
                    },
                },
            },
            "/receipts": {
                "get": {
                    "summary": "Public receipts (content-negotiated HTML or JSON)",
                    "description": "Returns HTML only when Accept contains text/html and not application/json, unless ?format=html or ?format=json forces a representation. Otherwise returns unchanged {receipts:[...]} JSON.",
                    "parameters": [
                        { "name": "format", "in": "query", "required": false, "schema": { "type": "string", "enum": ["html", "json"] }, "description": "Force HTML or JSON output" },
                        { "name": "Accept", "in": "header", "required": false, "schema": { "type": "string" }, "description": "text/html (without application/json) selects HTML when format is absent" }
                    ],
                    "responses": {
                        "200": {
                            "description": "Receipt records as JSON or HTML page",
                            "content": {
                                "application/json": receipts_json_content()["application/json"].clone(),
                                "text/html": { "schema": { "type": "string" } }
                            }
                        },
                        "500": { "description": "receipts_unavailable (JSON, or HTML page when HTML was negotiated)" }
                    }
                },
            },
            "/api/receipts": {
                "get": {
                    "summary": "Always-JSON public receipts list",
                    "responses": {
                        "200": { "description": "Receipt records JSON regardless of Accept", "content": receipts_json_content() },
                        "500": { "description": "receipts_unavailable", "content": error_content }
                    }
                }
            },
            "/assets/logo-mark.png": { "get": { "summary": "Embedded nav logo mark PNG", "responses": html_asset_response("image/png") } },
            "/assets/logo-owner.png": { "get": { "summary": "Embedded full logo PNG", "responses": html_asset_response("image/png") } },
            "/assets/banner.jpg": { "get": { "summary": "Embedded banner JPEG", "responses": html_asset_response("image/jpeg") } },
            "/assets/three.module.min.js": { "get": { "summary": "Vendored Three.js 0.170.0 module for the landing hero", "responses": html_asset_response("text/javascript") } },
            "/openapi.json": { "get": { "summary": "OpenAPI specification", "responses": { "200": { "description": "OpenAPI 3.1 document" } } } },
            "/docs": { "get": { "summary": "Human-readable API docs", "responses": { "200": html_response("HTML documentation") } } },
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
                "Error": {
                    "type": "object",
                    "properties": {
                        "error": { "type": "string", "example": "invalid_parameters" },
                        "message": { "type": "string" }
                    },
                    "required": ["error"]
                },
                "Quote": {
                    "type": "object",
                    "description": "Accepted, rejected, or redacted quote row. Preview rows use null for pricePerHourUsd, totalUsd, sourceUrl, and sourcePassage; rejected rows add rejectionReasons and comparable false.",
                    "properties": {
                        "provider": { "type": "string" },
                        "gpu": { "type": "string", "example": "H100" },
                        "variant": { "type": "string", "example": "SXM" },
                        "billing": { "type": "string", "example": "on-demand" },
                        "pricePerHourUsd": { "type": ["number", "null"] },
                        "totalUsd": { "type": ["number", "null"] },
                        "sourceUrl": { "type": ["string", "null"] },
                        "checkedAt": { "type": "string" },
                        "sourceType": { "type": "string" },
                        "sourcePassage": { "type": ["string", "null"] },
                        "sourcePassageKind": { "type": "string", "enum": ["provider-page", "live-api-field", "curated-snapshot", "redacted"] },
                        "snapshotHash": { "type": "string", "description": "Lowercase hex SHA-256 of canonical snapshot fields" },
                        "snapshotHashAlgorithm": { "type": "string", "example": "sha256" },
                        "comparable": { "type": "boolean" },
                        "redacted": { "type": "boolean", "description": "True only on redacted preview rows" },
                        "rejectionReasons": { "type": "array", "items": { "type": "string" }, "description": "Present on rejectedQuotes rows only" },
                        "evidenceId": { "type": ["string", "null"], "description": "Research-gateway evidence id when refreshed via gateway" },
                        "requestId": { "type": ["string", "null"], "description": "Research-gateway request id when refreshed via gateway" }
                    },
                    "required": ["provider", "gpu", "variant", "billing", "pricePerHourUsd", "totalUsd", "sourceUrl", "checkedAt", "sourceType", "sourcePassage", "sourcePassageKind", "snapshotHash", "snapshotHashAlgorithm"]
                },
                "Receipt": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "txHash": { "type": "string", "description": "Transaction hash, or empty string until a transaction is known" },
                        "payer": { "type": ["string", "null"] },
                        "amount": { "type": "string", "example": DEFAULT_PRICE_ATOMIC },
                        "network": { "type": "string", "example": NETWORK },
                        "asset": { "type": "string", "example": USDC_ASSET },
                        "resource": { "type": "string" },
                        "settledAt": { "type": "string", "format": "date-time" },
                        "status": { "type": "string", "example": "settled", "description": "Lifecycle status: settled, settlement_attempted, settlement_unknown:<attemptId>, or settlement_pending:<attemptId>" }
                    },
                    "required": ["id", "txHash", "payer", "amount", "network", "asset", "resource", "settledAt", "status"],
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

        let a100 = parse_quote_params(Some("gpu=A100")).unwrap();
        assert_eq!(a100.gpu, "A100");
        assert_eq!(a100.variant, "PCIe-80GB");

        let rtx = parse_quote_params(Some("gpu=rtx-4090")).unwrap();
        assert_eq!(rtx.gpu, "RTX4090");
        assert_eq!(rtx.variant, "standard");

        assert_eq!(
            parse_quote_params(Some("gpu=A100&variant=sxm-80gb")).unwrap().variant,
            "SXM-80GB"
        );
        assert!(parse_quote_params(Some("gpu=NOPE")).is_err());
        assert!(parse_quote_params(Some("gpu=RTX4090&variant=SXM")).is_err());
        assert!(parse_quote_params(Some("gpu=A100&variant=SXM")).is_err());
        assert!(parse_quote_params(Some("gpu=H100&variant=SXM")).is_ok());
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
        let docs_html =
            ui::docs_page(&inference::accuracy_report_with_keys(None, None), "20000");
        assert!(docs_html
            .contains("0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c"));
        assert!(docs_html.contains("This is not a mainnet payment."));
        assert!(docs_html.contains("https://rackcite.sieralabs.com/receipts"));
        assert!(spec["paths"]["/api/preview"]["get"]["description"]
            .as_str()
            .unwrap()
            .contains("sourcePassage"));
        assert!(spec["paths"]["/api/quote"]["get"]["description"]
            .as_str()
            .unwrap()
            .contains("snapshotHash"));
        assert!(docs_html.contains("/api/replay"));
        assert!(docs_html.contains("priceCents"));
        assert!(docs_html.contains("/api/catalog"));
    }

    #[test]
    fn catalog_endpoint_and_openapi_enums_cover_catalog() {
        let body = catalog_json();
        assert_eq!(body["count"], 39);
        let gpus = body["gpus"].as_array().unwrap();
        assert_eq!(gpus.len(), 39);
        let gh200 = gpus.iter().find(|g| g["gpu"] == "GH200").unwrap();
        assert_eq!(gh200["variants"][0]["variant"], "standard");
        assert!(gh200["variants"][0]["liveProviders"].as_array().unwrap().is_empty());
        assert_eq!(gh200["variants"][0]["curatedProviders"][0], "Lambda");
        let h100 = gpus.iter().find(|g| g["gpu"] == "H100").unwrap();
        assert_eq!(h100["variants"][0]["variant"], "SXM");
        assert!(h100["variants"][0]["liveProviders"][0].as_str().unwrap().starts_with("RunPod"));

        let spec = build_openapi();
        let gpu_enum = spec["paths"]["/api/quote"]["get"]["parameters"][0]["schema"]["enum"]
            .as_array()
            .unwrap();
        assert_eq!(gpu_enum.len(), 39);
        assert!(gpu_enum.iter().any(|v| v == "RTX4090"));
        assert!(spec["paths"]["/api/catalog"]["get"].is_object());
    }

    #[test]
    fn receipts_negotiation_preserves_json_contract() {
        // API clients (curl default, JSON accept, no accept) keep JSON.
        assert!(!receipts_wants_html(None, Some("*/*")));
        assert!(!receipts_wants_html(None, Some("application/json")));
        assert!(!receipts_wants_html(None, None));
        assert!(!receipts_wants_html(
            None,
            Some("text/html, application/json")
        ));
        // Browsers get HTML; explicit format wins over Accept.
        assert!(receipts_wants_html(
            None,
            Some("text/html,application/xhtml+xml")
        ));
        assert!(receipts_wants_html(Some("format=html"), Some("*/*")));
        assert!(!receipts_wants_html(
            Some("format=json"),
            Some("text/html")
        ));
        let spec = build_openapi();
        for path in [
            "/",
            "/dashboard",
            "/partials/preview",
            "/perks",
            "/docs",
            "/receipts",
            "/api/receipts",
            "/assets/logo-mark.png",
            "/assets/logo-owner.png",
            "/assets/banner.jpg",
            "/assets/three.module.min.js",
        ] {
            assert!(spec["paths"][path].is_object(), "missing OpenAPI path {path}");
        }
        assert!(spec["components"]["schemas"]["Receipt"]["properties"]["status"].is_object());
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
        for path in ["/api/replay", "/api/accuracy", "/admin/refresh-snapshot", "/api/catalog"] {
            assert!(spec["paths"][path].is_object(), "missing OpenAPI path {path}");
        }
        for field in ["sourcePassage", "snapshotHash", "evidenceId", "requestId"] {
            assert!(spec["components"]["schemas"]["Quote"]["properties"][field].is_object());
        }
    }
}
