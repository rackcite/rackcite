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
        .route("/llms.txt", get(llms_txt))
        .route("/.well-known/x402", get(well_known_x402))
        .route("/mcp", get(mcp_info).post(mcp))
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

async fn preview_fragment(
    raw_query: Option<&str>,
    price_atomic: &str,
) -> (StatusCode, String) {
    match parse_quote_params(raw_query) {
        Ok(params) => {
            let comparison = crate::compare::compare_quotes(
                &params.gpu,
                params.hours,
                &params.variant,
                &params.billing,
            )
            .await;
            let preview = preview_from_comparison(&comparison, &params);
            (
                StatusCode::OK,
                ui::render_preview_result(&params, &preview, price_atomic),
            )
        }
        Err(message) => ui::render_preview_error(&message),
    }
}

async fn dashboard(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let status = combined_status_json(&state.gateway_cfg, &state.snapshot_store).await;
    let query = normalize_dashboard_query(raw_query.as_deref());
    let fragment = preview_fragment(Some(&query), &state.cfg.price_atomic).await;
    let (code, html) = ui::dashboard_page(Some(&query), &status, fragment);
    (code, Html(html)).into_response()
}

fn normalize_dashboard_query(raw_query: Option<&str>) -> String {
    let query = raw_query.unwrap_or("");
    let mut pairs: Vec<String> = query.split('&').map(str::to_string).collect();
    let mut gpu_param: Option<String> = None;
    let mut variant_idx: Option<usize> = None;
    for (i, pair) in pairs.iter().enumerate() {
        let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
        match form_decode(key).as_str() {
            "gpu" if gpu_param.is_none() => gpu_param = Some(form_decode(val)),
            "variant" if variant_idx.is_none() => variant_idx = Some(i),
            _ => {}
        }
    }
    if let (Some(gpu), Some(idx)) = (gpu_param, variant_idx) {
        if let Some(canonical) = catalog::lookup_gpu(&gpu) {
            let (key, val) = pairs[idx]
                .split_once('=')
                .unwrap_or((pairs[idx].as_str(), ""));
            let key = key.to_string();
            let variant_raw = form_decode(val);
            if catalog::lookup_variant(canonical, &variant_raw).is_none() {
                if let Some(default) = catalog::default_variant(canonical) {
                    pairs[idx] = format!("{key}={}", default.variant);
                }
            }
        }
    }
    pairs.join("&")
}

async fn preview_partial(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let (code, html) =
        preview_fragment(raw_query.as_deref(), &state.cfg.price_atomic).await;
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


async fn llms_txt() -> impl IntoResponse {
    ([(CONTENT_TYPE, "text/plain; charset=utf-8")], "# RackCite\n\nCheapest comparable GPU rental quote, every row sourced and timestamped. Same variant, same billing mode; non-comparable rows rejected with reasons.\n\n- Free verdict preview: GET https://rackcite.sieralabs.com/api/preview?gpu=H100&variant=SXM&hours=168\n- Free replay with passages+hashes: GET https://rackcite.sieralabs.com/api/replay\n- Catalog: GET https://rackcite.sieralabs.com/api/catalog\n- Paid full cited ranking: GET https://rackcite.sieralabs.com/api/quote?gpu=H100&variant=SXM&hours=168&billing=on-demand (x402 v2 exact, 0.02 USDC, Monad eip155:143; unpaid returns HTTP 402)\n- MCP (JSON-RPC tools/list, tools/call): POST https://rackcite.sieralabs.com/mcp\n- x402 discovery: GET https://rackcite.sieralabs.com/.well-known/x402\n- OpenAPI: GET https://rackcite.sieralabs.com/openapi.json\n- Docs: https://rackcite.sieralabs.com/docs\n")
}
async fn well_known_x402(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({"x402Version":2,"service":"RackCite","description":"Cheapest comparable GPU quote, cited","resources":[{"resource":"https://rackcite.sieralabs.com/api/quote","method":"GET","scheme":"exact","network":NETWORK,"asset":USDC_ASSET,"amount":state.cfg.price_atomic,"priceUsdc":"0.02","payTo":state.cfg.pay_to}],"free":["/api/preview","/api/replay","/api/catalog","/llms.txt","/openapi.json"],"mcp":"https://rackcite.sieralabs.com/mcp"}))
}
async fn mcp_info(headers: axum::http::HeaderMap) -> Response {
    // Streamable HTTP clients probe GET for an event stream; this server
    // does not offer one, so say so instead of returning JSON they cannot use.
    let wants_event_stream = headers
        .get(ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.contains("text/event-stream"))
        .unwrap_or(false);
    if wants_event_stream {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    Json(json!({
        "service": "RackCite MCP",
        "transport": "JSON-RPC 2.0 over HTTP POST",
        "endpoint": "/mcp",
        "methods": ["initialize", "tools/list", "tools/call"],
        "tools": ["gpu_catalog", "preview_verdict", "replay_example", "quote_challenge"],
        "note": "Send JSON-RPC requests with POST; this GET response only describes the endpoint.",
        "docs": "/docs"
    }))
    .into_response()
}
async fn mcp(State(state): State<Arc<AppState>>, Json(req): Json<Value>) -> impl IntoResponse {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"rackcite","version":"1.0.0"}}),
        "tools/list" => json!({"tools":[
            {"name":"gpu_catalog","description":"List catalog GPU models and variants (free)","inputSchema":{"type":"object","properties":{}}},
            {"name":"preview_verdict","description":"Free real cheapest comparable verdict, limited fields","inputSchema":{"type":"object","properties":{"gpu":{"type":"string"},"variant":{"type":"string"},"hours":{"type":"integer"}},"required":["gpu"]}},
            {"name":"replay_example","description":"Free deterministic replay with source passages and snapshot hashes","inputSchema":{"type":"object","properties":{}}},
            {"name":"quote_challenge","description":"Paid full cited ranking via x402 0.02 USDC on Monad; returns the unpaid 402 challenge terms, payment happens over HTTP GET /api/quote","inputSchema":{"type":"object","properties":{"gpu":{"type":"string"},"variant":{"type":"string"},"hours":{"type":"integer"}},"required":["gpu"]}}
        ]}),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
            let args = req.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            let text = match name {
                "gpu_catalog" => catalog_json().to_string(),
                "replay_example" => compare::replay_example().to_string(),
                "preview_verdict" => {
                    let gpu=args.get("gpu").and_then(Value::as_str).unwrap_or("H100");
                    let variant=args.get("variant").and_then(Value::as_str).unwrap_or("");
                    let hours=match args.get("hours") { None=>168, Some(v)=>v.as_u64().unwrap_or(0) };
                    let q=format!("gpu={gpu}&variant={variant}&hours={hours}&billing=on-demand");
                    match parse_quote_params(Some(&q)) { Ok(params)=>{let c=compare::compare_quotes(&params.gpu,params.hours,&params.variant,&params.billing).await; preview_from_comparison(&c,&params).to_string()} Err(e)=>json!({"error":"invalid_parameters","message":e}).to_string() }
                }
                "quote_challenge" => json!({"x402Version":2,"scheme":"exact","network":NETWORK,"asset":USDC_ASSET,"amount":state.cfg.price_atomic,"priceUsdc":"0.02","payTo":state.cfg.pay_to,"resource":"https://rackcite.sieralabs.com/api/quote","note":"Call GET /api/quote unpaid for HTTP 402 PAYMENT-REQUIRED, then retry with PAYMENT-SIGNATURE."}).to_string(),
                _ => json!({"error":"unknown_tool","name":name}).to_string(),
            };
            json!({"content":[{"type":"text","text":text}],"isError":text.starts_with("{\"error\"")})
        }
        _ => return Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}})),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result}))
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
    let comparison = crate::compare::compare_quotes(
        &params.gpu,
        params.hours,
        &params.variant,
        &params.billing,
    )
    .await;
    Json(preview_from_comparison(&comparison, &params)).into_response()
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

const PREVIEW_LOCKED: [&str; 6] = [
    "full ranking",
    "other provider prices",
    "sourceUrl",
    "sourcePassage",
    "snapshotHash",
    "rejectedQuotes detail",
];

/// Pure projection of a full comparison into the free limited preview:
/// real cheapest comparable verdict only, no source URLs, passages, or hashes.
pub(crate) fn preview_from_comparison(comparison: &Value, params: &QuoteParams) -> Value {
    let quotes = comparison.get("quotes").and_then(Value::as_array);
    let quote_count = quotes.map(Vec::len).unwrap_or(0);
    let rejected_count = comparison
        .get("rejectedQuotes")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let first = quotes.and_then(|rows| rows.first());

    let (cheapest_provider, price_per_hour, total_usd, savings_usd, checked_at, source_type) =
        match first {
            Some(row) => (
                row.get("provider").cloned().unwrap_or(Value::Null),
                row.get("pricePerHourUsd").cloned().unwrap_or(Value::Null),
                row.get("totalUsd").cloned().unwrap_or(Value::Null),
                comparison
                    .get("savingsVsMostExpensiveUsd")
                    .cloned()
                    .unwrap_or(Value::Null),
                row.get("checkedAt").cloned().unwrap_or(Value::Null),
                row.get("sourceType").cloned().unwrap_or(Value::Null),
            ),
            None => (
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ),
        };

    let preview_quotes: Vec<Value> = first
        .map(|row| {
            vec![json!({
                "provider": row.get("provider").cloned().unwrap_or(Value::Null),
                "pricePerHourUsd": row.get("pricePerHourUsd").cloned().unwrap_or(Value::Null),
                "totalUsd": row.get("totalUsd").cloned().unwrap_or(Value::Null),
                "checkedAt": row.get("checkedAt").cloned().unwrap_or(Value::Null),
                "sourceType": row.get("sourceType").cloned().unwrap_or(Value::Null),
                "comparable": row.get("comparable").cloned().unwrap_or(json!(true)),
            })]
        })
        .unwrap_or_default();

    let generated_at = comparison
        .get("generatedAt")
        .filter(|v| !v.is_null())
        .cloned()
        .or_else(|| {
            first
                .and_then(|row| row.get("checkedAt"))
                .filter(|v| !v.is_null())
                .cloned()
        })
        .unwrap_or(Value::Null);

    let mut notes = vec![
        format!(
            "Free limited preview shows the real cheapest comparable verdict for this exact gpu+variant+hours (gpu={} variant={} hours={} billing={}). Full ranking, other provider prices, sourceUrl, sourcePassage, snapshotHash and rejectedQuotes detail are locked.",
            params.gpu, params.variant, params.hours, params.billing
        ),
        "Paid GET /api/quote unlocks full sourced detail for 0.02 USDC (20000 atomic units) on eip155:143 via x402 v2.".to_string(),
        "Free GET /api/replay is a fixed example with exact passages/hashes.".to_string(),
    ];
    if quote_count == 0 {
        notes.push(format!(
            "No comparable quote was found for this gpu+variant+billing right now (gpu={} variant={} billing={}); nothing was invented.",
            params.gpu, params.variant, params.billing
        ));
    }

    json!({
        "limited": true,
        "redacted": false,
        "gpu": params.gpu,
        "variant": params.variant,
        "hours": params.hours,
        "billing": params.billing,
        "generatedAt": generated_at,
        "verdict": {
            "cheapestProvider": cheapest_provider,
            "pricePerHourUsd": price_per_hour,
            "totalUsd": total_usd,
            "savingsVsMostExpensiveUsd": savings_usd,
            "quoteCount": quote_count,
            "rejectedCount": rejected_count,
            "checkedAt": checked_at,
            "sourceType": source_type,
        },
        "cheapestProvider": cheapest_provider,
        "savingsVsMostExpensiveUsd": savings_usd,
        "quotes": preview_quotes,
        "locked": PREVIEW_LOCKED,
        "notes": notes,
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
                    "summary": "Server-rendered limited preview console",
                    "description": "Form GET target. Runs the same comparison engine as paid /api/quote and renders the real cheapest comparable verdict (limited:true): provider, $/h, total, savings vs most expensive, comparable and rejected counts, checkedAt, and sourceType, while full ranking, other provider prices, source URLs, passages, and hashes stay locked. Renders an error panel with HTTP 400 on invalid parameters. The browser form uses fixed on-demand billing (hidden billing=on-demand field), inline hours validation (1..=8760 with aria-live feedback), GPU auto-navigation that preserves hours, and a Run free preview loading state plus refreshed/unchanged status text.",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": html_response("HTML dashboard with the real limited cheapest verdict, locked items list, and paid unlock panel"),
                        "400": html_response("HTML dashboard with rendered invalid_parameters error panel")
                    }
                }
            },
            "/partials/preview": {
                "get": {
                    "summary": "HTML fragment of the limited preview verdict",
                    "description": "Runs the real comparison engine and returns a limited:true HTML fragment with the real cheapest comparable verdict (provider, hourly price, total, savings, counts, checkedAt, sourceType), the locked items list, and the paid unlock panel. Full ranking and other provider prices and sources stay locked.",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": html_response("HTML fragment of the real limited cheapest verdict, locked items list, and paid panel"),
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
                    "summary": "Free limited preview with the real cheapest verdict",
                    "description": "Runs the same comparison engine as paid GET /api/quote and returns limited:true and redacted:false. Exposes the real cheapest comparable verdict plus at most one quotes row (only provider, pricePerHourUsd, totalUsd, checkedAt, sourceType, comparable). Full ranking, other provider prices, sourceUrl, sourcePassage, snapshotHash and rejectedQuotes detail are locked and omitted as keys. When no comparable quote exists, verdict price fields are null and quotes is empty.",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": {
                            "description": "Limited preview JSON (limited:true, redacted:false) with the real cheapest verdict and cheapest row only; other provider prices and source details locked",
                            "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Preview" } } }
                        },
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
                    "summary": "Comparable sourced GPU quote comparison (x402 v2 paid)", "x-payment-info": {"protocol":"x402","version":2,"scheme":"exact","network":"eip155:143","asset":"USDC","amount":"20000","priceUsdc":"0.02","discovery":"/.well-known/x402"},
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
            "/llms.txt": { "get": { "summary": "Agent-readable service summary", "responses": { "200": { "description": "text/plain llms.txt" } } } },
            "/.well-known/x402": { "get": { "summary": "x402 discovery document", "responses": { "200": { "description": "Paid resource terms" } } } },
            "/mcp": { "get": { "summary": "MCP endpoint description (JSON-RPC itself is POST)", "responses": { "200": { "description": "Endpoint, methods, and tools" } } }, "post": { "summary": "MCP JSON-RPC tools/list and tools/call (catalog, preview, replay, quote challenge)", "responses": { "200": { "description": "JSON-RPC response" } } } },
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
                    "description": "Accepted or rejected quote row from paid /api/quote or the free /api/replay example. Rejected rows add rejectionReasons and set comparable false. Free /api/preview rows use the reduced PreviewQuote shape instead.",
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
                        "sourcePassageKind": { "type": "string", "enum": ["provider-page", "live-api-field", "curated-snapshot"] },
                        "snapshotHash": { "type": "string", "description": "Lowercase hex SHA-256 of canonical snapshot fields" },
                        "snapshotHashAlgorithm": { "type": "string", "example": "sha256" },
                        "comparable": { "type": "boolean" },
                        "rejectionReasons": { "type": "array", "items": { "type": "string" }, "description": "Present on rejectedQuotes rows only" },
                        "evidenceId": { "type": ["string", "null"], "description": "Research-gateway evidence id when refreshed via gateway" },
                        "requestId": { "type": ["string", "null"], "description": "Research-gateway request id when refreshed via gateway" }
                    },
                    "required": ["provider", "gpu", "variant", "billing", "pricePerHourUsd", "totalUsd", "sourceUrl", "checkedAt", "sourceType", "sourcePassage", "sourcePassageKind", "snapshotHash", "snapshotHashAlgorithm"]
                },
                "PreviewQuote": {
                    "type": "object",
                    "description": "Reduced cheapest-only row in free /api/preview: source URL, passage, hash, evidence IDs, and gpu/variant/billing repeat fields are omitted.",
                    "additionalProperties": false,
                    "properties": {
                        "provider": { "type": ["string", "null"] },
                        "pricePerHourUsd": { "type": ["number", "null"] },
                        "totalUsd": { "type": ["number", "null"] },
                        "checkedAt": { "type": ["string", "null"] },
                        "sourceType": { "type": ["string", "null"] },
                        "comparable": { "type": "boolean" }
                    },
                    "required": ["provider", "pricePerHourUsd", "totalUsd", "checkedAt", "sourceType", "comparable"]
                },
                "PreviewVerdict": {
                    "type": "object",
                    "properties": {
                        "cheapestProvider": { "type": ["string", "null"] },
                        "pricePerHourUsd": { "type": ["number", "null"] },
                        "totalUsd": { "type": ["number", "null"] },
                        "savingsVsMostExpensiveUsd": { "type": ["number", "null"] },
                        "quoteCount": { "type": "integer", "minimum": 0 },
                        "rejectedCount": { "type": "integer", "minimum": 0 },
                        "checkedAt": { "type": ["string", "null"] },
                        "sourceType": { "type": ["string", "null"] }
                    },
                    "required": ["cheapestProvider", "pricePerHourUsd", "totalUsd", "savingsVsMostExpensiveUsd", "quoteCount", "rejectedCount", "checkedAt", "sourceType"]
                },
                "Preview": {
                    "type": "object",
                    "description": "Free limited preview payload: real cheapest comparable verdict with other prices, full ranking, and source details locked.",
                    "properties": {
                        "limited": { "type": "boolean", "const": true },
                        "redacted": { "type": "boolean", "const": false },
                        "gpu": { "type": "string" },
                        "variant": { "type": "string" },
                        "hours": { "type": "integer" },
                        "billing": { "type": "string" },
                        "generatedAt": { "type": ["string", "null"] },
                        "verdict": { "$ref": "#/components/schemas/PreviewVerdict" },
                        "cheapestProvider": { "type": ["string", "null"] },
                        "savingsVsMostExpensiveUsd": { "type": ["number", "null"] },
                        "quotes": { "type": "array", "maxItems": 1, "items": { "$ref": "#/components/schemas/PreviewQuote" } },
                        "locked": { "type": "array", "items": { "type": "string" }, "example": ["full ranking", "other provider prices", "sourceUrl", "sourcePassage", "snapshotHash", "rejectedQuotes detail"] },
                        "notes": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["limited", "redacted", "gpu", "variant", "hours", "billing", "generatedAt", "verdict", "cheapestProvider", "savingsVsMostExpensiveUsd", "quotes", "locked", "notes"]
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
    fn dashboard_query_normalizes_stale_variant_only() {
        let normalized =
            normalize_dashboard_query(Some("gpu=RTX4090&variant=SXM&hours=72&billing=on-demand"));
        assert_eq!(
            normalized,
            "gpu=RTX4090&variant=standard&hours=72&billing=on-demand"
        );
        let params = parse_quote_params(Some(&normalized)).unwrap();
        assert_eq!(params.gpu, "RTX4090");
        assert_eq!(params.variant, "standard");
        assert_eq!(params.hours, 72);
        assert_eq!(params.billing, "on-demand");

        let a100 = normalize_dashboard_query(Some("gpu=A100&variant=SXM&hours=12"));
        assert_eq!(a100, "gpu=A100&variant=PCIe-80GB&hours=12");

        let valid = "gpu=H100&variant=SXM&hours=24&billing=on-demand";
        assert_eq!(normalize_dashboard_query(Some(valid)), valid);
        let no_variant = "gpu=RTX4090&hours=24";
        assert_eq!(normalize_dashboard_query(Some(no_variant)), no_variant);
        let bad_gpu = "gpu=NOPE&variant=SXM&hours=24";
        assert_eq!(normalize_dashboard_query(Some(bad_gpu)), bad_gpu);

        let bad_hours = normalize_dashboard_query(Some("gpu=RTX4090&variant=SXM&hours=0"));
        assert!(parse_quote_params(Some(&bad_hours)).is_err());
        let bad_billing = normalize_dashboard_query(Some("gpu=RTX4090&variant=SXM&billing=spot"));
        assert!(parse_quote_params(Some(&bad_billing)).is_err());
        assert_eq!(normalize_dashboard_query(None), "");
    }

    fn fixture_comparison() -> Value {
        json!({
            "gpu": "H100",
            "hours": 168,
            "variant": "SXM",
            "billing": "on-demand",
            "generatedAt": "2026-12-24T12:00:00Z",
            "quotes": [
                {
                    "provider": "AlphaCheapestFixture",
                    "gpu": "H100",
                    "variant": "SXM",
                    "billing": "on-demand",
                    "pricePerHourUsd": 2.31,
                    "totalUsd": 388.08,
                    "sourceUrl": "https://alpha-cheapest.fixture/secret-page",
                    "checkedAt": "2026-12-24T11:59:00Z",
                    "sourceType": "live-api",
                    "sourcePassage": "SECRET_ALPHA_PASSAGE_TEXT",
                    "sourcePassageKind": "live-api-field",
                    "snapshotHash": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "snapshotHashAlgorithm": "sha256",
                    "comparable": true,
                    "evidenceId": "ev_secret_alpha_999",
                    "requestId": "req_secret_alpha_999"
                },
                {
                    "provider": "ZuluExpensiveFixture",
                    "gpu": "H100",
                    "variant": "SXM",
                    "billing": "on-demand",
                    "pricePerHourUsd": 5.17,
                    "totalUsd": 868.56,
                    "sourceUrl": "https://zulu-expensive.fixture/secret-page",
                    "checkedAt": "2026-12-24T11:58:00Z",
                    "sourceType": "curated",
                    "sourcePassage": "SECRET_ZULU_PASSAGE_TEXT",
                    "sourcePassageKind": "provider-page",
                    "snapshotHash": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "snapshotHashAlgorithm": "sha256",
                    "comparable": true,
                    "evidenceId": "ev_secret_zulu_888"
                }
            ],
            "rejectedQuotes": [
                {
                    "provider": "RejectedCheapFixture",
                    "gpu": "H100",
                    "variant": "PCIe",
                    "billing": "on-demand",
                    "pricePerHourUsd": 1.19,
                    "totalUsd": 199.92,
                    "sourceUrl": "https://rejected.fixture/secret-page",
                    "checkedAt": "2026-12-24T11:57:00Z",
                    "sourceType": "curated",
                    "sourcePassage": "SECRET_REJECTED_PASSAGE_TEXT",
                    "sourcePassageKind": "provider-page",
                    "snapshotHash": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                    "snapshotHashAlgorithm": "sha256",
                    "comparable": false,
                    "rejectionReasons": ["variant PCIe != SXM"]
                }
            ],
            "cheapestProvider": "AlphaCheapestFixture",
            "savingsVsMostExpensiveUsd": 480.48,
            "notes": ["ZuluExpensiveFixture at 5.17/h vs RejectedCheapFixture at 1.19/h"]
        })
    }

    fn fixture_params() -> QuoteParams {
        QuoteParams {
            gpu: "H100".to_string(),
            hours: 168,
            variant: "SXM".to_string(),
            billing: "on-demand".to_string(),
        }
    }

    fn assert_no_locked_keys(value: &Value) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    assert!(
                        !matches!(
                            key.as_str(),
                            "sourceUrl"
                                | "sourcePassage"
                                | "sourcePassageKind"
                                | "snapshotHash"
                                | "snapshotHashAlgorithm"
                                | "evidenceId"
                                | "requestId"
                                | "rejectedQuotes"
                        ),
                        "locked key leaked in preview: {key}"
                    );
                    assert_no_locked_keys(child);
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_no_locked_keys(item);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn preview_from_comparison_exposes_real_cheapest_only() {
        let out = preview_from_comparison(&fixture_comparison(), &fixture_params());
        assert_eq!(out["limited"], true);
        assert_eq!(out["redacted"], false);
        assert_eq!(out["gpu"], "H100");
        assert_eq!(out["variant"], "SXM");
        assert_eq!(out["hours"], 168);
        assert_eq!(out["billing"], "on-demand");
        assert_eq!(out["generatedAt"], "2026-12-24T12:00:00Z");

        let verdict = &out["verdict"];
        assert_eq!(verdict["cheapestProvider"], "AlphaCheapestFixture");
        assert_eq!(verdict["pricePerHourUsd"], 2.31);
        assert_eq!(verdict["totalUsd"], 388.08);
        assert_eq!(verdict["savingsVsMostExpensiveUsd"], 480.48);
        assert_eq!(verdict["quoteCount"], 2);
        assert_eq!(verdict["rejectedCount"], 1);
        assert_eq!(verdict["checkedAt"], "2026-12-24T11:59:00Z");
        assert_eq!(verdict["sourceType"], "live-api");
        assert_eq!(out["cheapestProvider"], verdict["cheapestProvider"]);
        assert_eq!(
            out["savingsVsMostExpensiveUsd"],
            verdict["savingsVsMostExpensiveUsd"]
        );

        let rows = out["quotes"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        let mut keys: Vec<&str> = rows[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "checkedAt",
                "comparable",
                "pricePerHourUsd",
                "provider",
                "sourceType",
                "totalUsd"
            ]
        );
        assert_eq!(rows[0]["provider"], "AlphaCheapestFixture");
        assert_eq!(rows[0]["comparable"], true);

        assert_eq!(
            out["locked"],
            json!([
                "full ranking",
                "other provider prices",
                "sourceUrl",
                "sourcePassage",
                "snapshotHash",
                "rejectedQuotes detail"
            ])
        );

        assert_no_locked_keys(&out);
        let serialized = serde_json::to_string(&out).unwrap();
        for forbidden in [
            "ZuluExpensiveFixture",
            "5.17",
            "868.56",
            "RejectedCheapFixture",
            "1.19",
            "199.92",
            "SECRET_",
            "alpha-cheapest.fixture",
            "zulu-expensive.fixture",
            "rejected.fixture",
            "ev_secret_",
            "req_secret_",
            "aaaaaaaaaaaaaaaaaaaaaaaa",
            "bbbbbbbbbbbbbbbbbbbbbbbb",
            "cccccccccccccccccccccccc",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "preview leaked forbidden content: {forbidden}"
            );
        }

        let notes = serde_json::to_string(&out["notes"]).unwrap();
        for expected in [
            "real cheapest comparable verdict",
            "sourceUrl, sourcePassage, snapshotHash and rejectedQuotes detail are locked",
            "0.02 USDC",
            "20000 atomic units",
            "eip155:143",
            "x402 v2",
            "GET /api/replay",
        ] {
            assert!(notes.contains(expected), "notes missing {expected}: {notes}");
        }
    }

    #[test]
    fn preview_from_comparison_empty_quotes_nulls_verdict_honestly() {
        let mut comparison = fixture_comparison();
        comparison["quotes"] = json!([]);
        comparison["savingsVsMostExpensiveUsd"] = json!(0.0);
        comparison["cheapestProvider"] = Value::Null;
        comparison["notes"] = json!(["ZuluExpensiveFixture leaked note 5.17"]);

        let out = preview_from_comparison(&comparison, &fixture_params());
        assert_eq!(out["limited"], true);
        assert_eq!(out["redacted"], false);
        let verdict = &out["verdict"];
        for field in [
            "cheapestProvider",
            "pricePerHourUsd",
            "totalUsd",
            "savingsVsMostExpensiveUsd",
            "checkedAt",
            "sourceType",
        ] {
            assert!(verdict[field].is_null(), "expected null verdict.{field}");
        }
        assert_eq!(verdict["quoteCount"], 0);
        assert_eq!(verdict["rejectedCount"], 1);
        assert!(out["cheapestProvider"].is_null());
        assert!(out["savingsVsMostExpensiveUsd"].is_null());
        assert_eq!(out["quotes"], json!([]));
        assert_eq!(out["locked"], json!(PREVIEW_LOCKED));

        let notes: Vec<&str> = out["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(notes.iter().any(|n| n
            .to_lowercase()
            .contains("no comparable quote was found")));
        assert!(notes.iter().any(|n| n.contains("nothing was invented")));
        let serialized = serde_json::to_string(&out).unwrap();
        assert!(!serialized.contains("ZuluExpensiveFixture"));
        assert!(!serialized.contains("RejectedCheapFixture"));
        assert_no_locked_keys(&out);
    }

    #[test]
    fn agent_surface_openapi_payment_info_and_paths() {
        let spec = build_openapi();
        for path in ["/llms.txt", "/.well-known/x402", "/mcp"] {
            assert!(spec["paths"][path].is_object(), "missing {path}");
        }
        let info = &spec["paths"]["/api/quote"]["get"]["x-payment-info"];
        assert_eq!(info["protocol"], "x402");
        assert_eq!(info["network"], "eip155:143");
        assert_eq!(info["priceUsdc"], "0.02");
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
    fn openapi_preview_and_dashboard_describe_real_limited_verdict() {
        let spec = build_openapi();
        let preview_get = &spec["paths"]["/api/preview"]["get"];
        let preview_text = format!(
            "{} {} {}",
            preview_get["summary"].as_str().unwrap(),
            preview_get["description"].as_str().unwrap(),
            preview_get["responses"]["200"]["description"]
                .as_str()
                .unwrap()
        );
        assert!(preview_text.contains("limited"));
        assert!(preview_text.contains("cheapest"));
        assert!(!preview_text.contains("redacted sample"));
        assert!(!preview_text.contains("sample-provider"));

        for path in ["/dashboard", "/partials/preview"] {
            let get = &spec["paths"][path]["get"];
            let text = format!(
                "{} {} {}",
                get["summary"].as_str().unwrap_or(""),
                get["description"].as_str().unwrap_or(""),
                get["responses"]["200"]["description"]
                    .as_str()
                    .unwrap_or("")
            );
            assert!(
                !text.to_lowercase().contains("redacted"),
                "{path} OpenAPI copy still mentions redacted: {text}"
            );
            assert!(text.contains("cheapest"), "{path} should mention cheapest");
        }

        let quote_schema = &spec["components"]["schemas"]["Quote"];
        assert!(quote_schema["properties"]["redacted"].is_null());
        let kinds = quote_schema["properties"]["sourcePassageKind"]["enum"]
            .as_array()
            .unwrap();
        assert!(!kinds.iter().any(|k| k == "redacted"));
        assert!(spec["components"]["schemas"]["Preview"]["properties"]["quotes"]
            .is_object());
        let docs_html =
            ui::docs_page(&inference::accuracy_report_with_keys(None, None), "20000");
        assert!(!docs_html.to_lowercase().contains("redacted"));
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
