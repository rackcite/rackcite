#![recursion_limit = "512"]
mod accounts;
mod analytics;
mod catalog;
mod compare;
mod fixing;
mod gateway;
mod inference;
mod live;
mod perks;
mod receipts;
mod ui;
mod verdict_accuracy;
mod waitlist;
mod x402;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, RawQuery, Request, State};
use axum::http::header::{
    HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST,
    LOCATION, SET_COOKIE, VARY,
};
use axum::http::{StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::net::{IpAddr, SocketAddr};
use serde_json::{json, Value};

use receipts::{new_receipt_id, Receipt, ReceiptStore, SettlementClaim};
use x402::{
    encode_base64_json, rfc3339_now, Facilitator, X402Config, BASE_NETWORK, BASE_USDC_ASSET,
    DEFAULT_PRICE_ATOMIC, NETWORK, USDC_ASSET,
};

struct AppState {
    cfg: X402Config,
    http_client: reqwest::Client,
    store: ReceiptStore,
    gateway_cfg: Arc<gateway::GatewayConfig>,
    snapshot_store: gateway::SnapshotStore,
    accounts: accounts::AccountStore,
    fixings: fixing::FixingStore,
    quote_cache: live::QuoteCache,
    activity: live::ActivityLog,
    login_limiter: accounts::RateLimiter,
    signup_limiter: accounts::RateLimiter,
    waitlist: waitlist::WaitlistStore,
    verdict_accuracy: verdict_accuracy::VerdictAccuracyStore,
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

    let accounts = match accounts::AccountStore::from_env() {
        Ok(store) => store,
        Err(err) => {
            eprintln!("account store unavailable: {err}");
            std::process::exit(1);
        }
    };

    let state = Arc::new(AppState {
        cfg,
        http_client,
        store: ReceiptStore::from_env(),
        gateway_cfg,
        snapshot_store,
        accounts,
        fixings: fixing::FixingStore::from_env(),
        quote_cache: live::QuoteCache::default(),
        activity: live::ActivityLog::default(),
        login_limiter: accounts::RateLimiter::default(),
        signup_limiter: accounts::RateLimiter::default(),
        waitlist: waitlist::WaitlistStore::from_env(),
        verdict_accuracy: verdict_accuracy::VerdictAccuracyStore::from_env(),
    });

    spawn_fixing_loop(state.clone());
    spawn_verdict_accuracy_loop(state.clone());

    let app = build_app(state);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .expect("failed to bind port");
    println!("RackCite listening on http://0.0.0.0:{port}");
    if let Err(err) = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    {
        eprintln!("server error: {err}");
        std::process::exit(1);
    }
}

fn build_app(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(landing))
        .route("/console", get(console_view))
        .route("/pricing", get(pricing_view))
        .route("/accuracy", get(accuracy_view))
        .route("/dashboard", get(account_dashboard_view))
        .route("/signup", get(signup_get).post(signup_post))
        .route("/login", get(login_get).post(login_post))
        .route("/logout", post(logout_post).get(logout_get))
        .route("/dashboard/api-keys", post(api_keys_create))
        .route("/dashboard/api-keys/revoke", post(api_keys_revoke))
        .route("/dashboard/watchlist", post(watchlist_add))
        .route("/dashboard/watchlist/remove", post(watchlist_remove))
        .route("/fixing", get(fixing_view))
        .route("/api/fixing", get(api_fixing_latest))
        .route("/api/fixing/history", get(api_fixing_history))
        .route("/api/live/feed", get(api_live_feed))
        .route("/partials/preview", get(preview_partial))
        .route("/perks", get(perks_page))
        .route("/health", get(health))
        .route("/api/preview", get(preview))
        .route("/api/waitlist", post(api_waitlist))
        .route("/api/replay", get(replay))
        .route("/api/catalog", get(api_catalog))
        .route("/api/quote", get(quote))
        .route("/receipts", get(receipts_list))
        .route("/api/receipts", get(receipts_json))
        .route("/openapi.json", get(openapi))
        .route("/llms.txt", get(llms_txt))
        .route("/.well-known/x402", get(well_known_x402))
        .route("/.well-known/402index-verify.txt", get(index402_verify_txt))
        .route("/mcp", get(mcp_info).post(mcp))
        .route("/docs", get(docs))
        .route("/status", get(status))
        .route("/api/accuracy", get(accuracy))
        .route("/api/verdict-accuracy", get(api_verdict_accuracy))
        .route("/assets/logo-mark.png", get(logo_mark_asset))
        .route("/assets/logo-owner.png", get(logo_owner_asset))
        .route("/assets/banner.jpg", get(banner_asset))
        .route("/assets/three.module.min.js", get(three_module_asset))
        .route("/admin/refresh-snapshot", post(refresh_snapshot_admin))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(65_536))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

fn spawn_fixing_loop(state: Arc<AppState>) {
    tokio::spawn(async move {
        let interval_secs = fixing::fixing_interval_secs_from_env();
        loop {
            let rows = live::compute_fixing_rows(&state.quote_cache).await;
            match state
                .fixings
                .record_if_due(rows, accounts::now_unix(), interval_secs)
                .await
            {
                Ok(Some(_)) | Ok(None) => {}
                Err(err) => eprintln!("fixing snapshot write failed: {err}"),
            }
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
        }
    });
}

fn spawn_verdict_accuracy_loop(state: Arc<AppState>) {
    tokio::spawn(async move {
        let interval = verdict_accuracy::interval_secs_from_env();
        let pairs = verdict_accuracy::scope_pairs();
        loop {
            // Reuse the shared 60s quote cache (same 168h on-demand keys as the
            // full-catalog fixing sweep) so upstream load is not doubled.
            let results = state
                .quote_cache
                .compare_many(&pairs, verdict_accuracy::DEFAULT_QUERY_HOURS)
                .await;
            let current: Vec<(String, String, verdict_accuracy::CheapestQuote)> = results
                .iter()
                .filter_map(|(gpu, variant, comp)| {
                    verdict_accuracy::cheapest_from_comparison(comp)
                        .map(|q| (gpu.clone(), variant.clone(), q))
                })
                .collect();
            if let Err(err) = state
                .verdict_accuracy
                .record_cycle(
                    &pairs,
                    verdict_accuracy::DEFAULT_QUERY_BILLING,
                    verdict_accuracy::DEFAULT_QUERY_HOURS,
                    &current,
                    accounts::now_unix(),
                    interval,
                )
                .await
            {
                eprintln!("verdict accuracy cycle write failed: {err}");
            }
            tokio::time::sleep(Duration::from_secs(interval)).await;
        }
    });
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

fn cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    for raw in headers.get_all(COOKIE).iter() {
        let Ok(line) = raw.to_str() else { continue };
        for pair in line.split(';') {
            let Some((k, v)) = pair.trim().split_once('=') else { continue };
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty()
                    && val.len() <= 256
                    && val.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn is_https(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

fn build_cookie(name: &str, value: &str, max_age: i64, http_only: bool, secure: bool) -> String {
    let mut out = format!("{name}={value}; Path=/; Max-Age={max_age}; SameSite=Lax");
    if http_only {
        out.push_str("; HttpOnly");
    }
    if secure {
        out.push_str("; Secure");
    }
    out
}

fn session_cookie_header(token: &str, secure: bool, max_age: i64) -> String {
    build_cookie(accounts::SESSION_COOKIE, token, max_age, true, secure)
}

fn add_set_cookies(resp: &mut Response, cookies: Vec<String>) {
    for cookie in cookies {
        if let Ok(val) = HeaderValue::from_str(&cookie) {
            resp.headers_mut().append(SET_COOKIE, val);
        }
    }
}

fn redirect_see_other(location: &str, cookies: Vec<String>) -> Response {
    let mut resp = StatusCode::SEE_OTHER.into_response();
    if let Ok(val) = HeaderValue::from_str(location) {
        resp.headers_mut().insert(LOCATION, val);
    }
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    add_set_cookies(&mut resp, cookies);
    resp
}

fn html_auth_response(status: StatusCode, html: String, cookies: Vec<String>) -> Response {
    let mut resp = (status, Html(html)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept, Cookie"));
    add_set_cookies(&mut resp, cookies);
    resp
}

/// Full HTML pages embed `PageViewer` (email, CSRF token) in the nav/forms, so
/// they must never be stored by shared or browser caches and vary on Cookie.
fn viewer_html_response(status: StatusCode, html: String) -> Response {
    html_auth_response(status, html, vec![])
}

async fn current_session(state: &AppState, headers: &axum::http::HeaderMap) -> Option<accounts::Session> {
    let token = cookie_value(headers, accounts::SESSION_COOKIE)?;
    state.accounts.find_session(&token).await
}

async fn page_viewer(
    state: &AppState,
    headers: &axum::http::HeaderMap,
) -> (Option<ui::PageViewer>, Option<accounts::Session>) {
    if let Some(session) = current_session(state, headers).await {
        if let Some(user) = state.accounts.get_user(&session.user_id).await {
            let viewer = ui::PageViewer {
                email: user.email,
                csrf_token: session.csrf_token.clone(),
            };
            return (Some(viewer), Some(session));
        }
    }
    (None, None)
}

fn anon_csrf(headers: &axum::http::HeaderMap) -> Result<(String, bool), String> {
    if let Some(existing) = cookie_value(headers, accounts::CSRF_COOKIE) {
        if (32..=128).contains(&existing.len()) && existing.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok((existing, false));
        }
    }
    Ok((accounts::random_hex(32)?, true))
}

async fn csrf_context(
    state: &AppState,
    headers: &axum::http::HeaderMap,
) -> Result<(Option<accounts::Session>, String, bool), String> {
    if let Some(session) = current_session(state, headers).await {
        let token = session.csrf_token.clone();
        return Ok((Some(session), token, false));
    }
    let (token, needs_cookie) = anon_csrf(headers)?;
    Ok((None, token, needs_cookie))
}

fn randomness_unavailable_html() -> Response {
    html_auth_response(
        StatusCode::SERVICE_UNAVAILABLE,
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>503 — RackCite</title></head><body style=\"background:#050607;color:#F3F5F8;font-family:sans-serif;padding:40px\"><h1>503 — Security service unavailable</h1><p>Secure randomness is temporarily unavailable. Please try again shortly.</p><p><a style=\"color:#A3E635\" href=\"/login\">Log in</a></p></body></html>".to_string(),
        vec![],
    )
}

fn csrf_valid(
    headers: &axum::http::HeaderMap,
    form: &HashMap<String, String>,
    session: Option<&accounts::Session>,
) -> bool {
    let submitted = form.get("_csrf").map(String::as_str).unwrap_or("");
    if submitted.is_empty() {
        return false;
    }
    let expected = match session {
        Some(s) => s.csrf_token.clone(),
        None => match cookie_value(headers, accounts::CSRF_COOKIE) {
            Some(v) => v,
            None => return false,
        },
    };
    accounts::constant_time_eq(submitted.as_bytes(), expected.as_bytes())
}

fn parse_form_body(body: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let raw = String::from_utf8_lossy(body);
    for pair in raw.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = form_decode(k);
        let val = form_decode(v);
        if key.len() <= 64 {
            out.entry(key).or_insert(val);
        }
    }
    out
}

const SIGNUP_RATE_MAX: usize = 20;
const SIGNUP_RATE_WINDOW_SECS: i64 = 3600;

fn is_trusted_proxy_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local()
        }
    }
}

/// Rate-limit client key. `X-Forwarded-For` is only consulted when the socket
/// peer is a private/loopback proxy (e.g. Traefik on the same host or Docker
/// network); direct public peers always use their socket address. Chains are
/// parsed right-to-left so an attacker-supplied prefix on the left cannot
/// override the closest untrusted hop. Malformed or empty chains fall back to
/// the socket peer address.
fn client_ip(headers: &axum::http::HeaderMap, remote: SocketAddr) -> String {
    let peer = remote.ip();
    if !is_trusted_proxy_ip(peer) {
        return peer.to_string();
    }
    let mut chain: Vec<IpAddr> = Vec::new();
    for value in headers.get_all("x-forwarded-for").iter() {
        let Ok(s) = value.to_str() else {
            return peer.to_string();
        };
        for part in s.split(',') {
            let Ok(ip) = part.trim().parse::<IpAddr>() else {
                return peer.to_string();
            };
            chain.push(ip);
        }
    }
    for ip in chain.iter().rev() {
        if !is_trusted_proxy_ip(*ip) {
            return ip.to_string();
        }
    }
    peer.to_string()
}

fn query_param(raw_query: Option<&str>, name: &str) -> Option<String> {
    raw_query?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if form_decode(k) == name {
            Some(form_decode(v))
        } else {
            None
        }
    })
}

fn presented_api_key(headers: &axum::http::HeaderMap) -> Option<String> {
    if let Some(v) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(v) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some((scheme, tok)) = v.split_once(' ') {
            if scheme.eq_ignore_ascii_case("bearer") {
                let t = tok.trim();
                if t.starts_with("rc_") {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

/// Optional account attribution via API key or session cookie. A presented but
/// invalid/revoked API key always fails closed with a generic 401. Never used
/// to bypass x402 payment on /api/quote.
async fn request_user_id(
    state: &AppState,
    headers: &axum::http::HeaderMap,
) -> Result<Option<String>, Response> {
    if let Some(key) = presented_api_key(headers) {
        return match state.accounts.authenticate_api_key(&key).await {
            Some((user_id, _)) => Ok(Some(user_id)),
            None => Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "invalid_api_key", "message": "Invalid or revoked API key"})),
            )
                .into_response()),
        };
    }
    if let Some(session) = current_session(state, headers).await {
        return Ok(Some(session.user_id));
    }
    Ok(None)
}

fn forbidden_response() -> Response {
    (
        StatusCode::FORBIDDEN,
        Html("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>403 — RackCite</title></head><body style=\"background:#050607;color:#F3F5F8;font-family:sans-serif;padding:40px\"><h1>403 — Security check failed</h1><p>The form security token was missing or invalid. Go back, reload the page, and submit again.</p><p><a style=\"color:#A3E635\" href=\"/login\">Log in</a> · <a style=\"color:#A3E635\" href=\"/dashboard\">Dashboard</a></p></body></html>"),
    )
        .into_response()
}

async fn landing(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let (viewer, _) = page_viewer(&state, &headers).await;
    let snapshot = state.snapshot_store.load().await;
    let feed = live::build_live_feed(
        &state.quote_cache,
        &state.fixings,
        &state.store,
        &state.activity,
    )
    .await;
    viewer_html_response(
        StatusCode::OK,
        ui::landing_page(
            &compare::replay_example(),
            &snapshot.rows,
            &state.cfg.price_atomic,
            viewer.as_ref(),
            &feed,
        ),
    )
}

async fn docs(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let (viewer, _) = page_viewer(&state, &headers).await;
    viewer_html_response(
        StatusCode::OK,
        ui::docs_page(
            &inference::accuracy_report(),
            &state.cfg.price_atomic,
            viewer.as_ref(),
        ),
    )
}

/// Runs a real comparison and renders its limited preview HTML fragment.
/// Returns (status, fragment, optional (params, comparison)) so callers can
/// attribute usage and record public-safe activity events without recomputing.
async fn run_preview_fragment(
    state: &AppState,
    raw_query: Option<&str>,
) -> (StatusCode, String, Option<(QuoteParams, Value)>) {
    match parse_quote_params(raw_query) {
        Ok(params) => {
            let comparison = state
                .quote_cache
                .compare(&params.gpu, &params.variant, params.hours)
                .await;
            let preview = preview_from_comparison(&comparison, &params);
            (
                StatusCode::OK,
                ui::render_preview_result(&params, &preview, &state.cfg.price_atomic),
                Some((params, comparison)),
            )
        }
        Err(message) => {
            let (code, html) = ui::render_preview_error(&message);
            (code, html, None)
        }
    }
}

async fn record_preview_side_effects(
    state: &AppState,
    uid: Option<&str>,
    params: &QuoteParams,
    comparison: &Value,
) {
    let first = comparison
        .get("quotes")
        .and_then(Value::as_array)
        .and_then(|q| q.first());
    let prov = first
        .and_then(|r| r.get("provider"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let price = first
        .and_then(|r| r.get("pricePerHourUsd"))
        .and_then(Value::as_f64);
    let total = first.and_then(|r| r.get("totalUsd")).and_then(Value::as_f64);
    if let Some(uid) = uid {
        state
            .accounts
            .record_usage(
                uid,
                accounts::UsageKind::Preview,
                &params.gpu,
                &params.variant,
                params.hours,
                prov,
                price,
                total,
            )
            .await;
    }
    state
        .activity
        .record("preview", Some(&params.gpu), Some(&params.variant))
        .await;
}

async fn console_view(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    headers: axum::http::HeaderMap,
) -> Response {
    let uid = match request_user_id(&state, &headers).await {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    let status = combined_status_json(&state.gateway_cfg, &state.snapshot_store).await;
    let query = normalize_dashboard_query(raw_query.as_deref());
    let (frag_code, frag_html, info) = run_preview_fragment(&state, Some(&query)).await;
    if let Some((params, comp)) = &info {
        record_preview_side_effects(&state, uid.as_deref(), params, comp).await;
    }
    let frag = (frag_code, frag_html);
    let (viewer, _) = page_viewer(&state, &headers).await;
    let feed = live::build_live_feed(
        &state.quote_cache,
        &state.fixings,
        &state.store,
        &state.activity,
    )
    .await;
    let (page_code, html) = ui::console_page(Some(&query), &status, frag, viewer.as_ref(), &feed);
    html_auth_response(page_code, html, vec![])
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

async fn pricing_view(State(state): State<Arc<AppState>>, headers: axum::http::HeaderMap) -> Response {
    analytics::capture("pricing_view", json!({"$lib": "rackcite-rust"}));
    let (viewer, _) = page_viewer(&state, &headers).await;
    viewer_html_response(StatusCode::OK, ui::pricing_page(viewer.as_ref()))
}

async fn accuracy_view(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let (viewer, _) = page_viewer(&state, &headers).await;
    let interval = verdict_accuracy::interval_secs_from_env();
    match state.verdict_accuracy.list().await {
        Ok(entries) => {
            let summary = verdict_accuracy::summary_json(&entries, interval);
            viewer_html_response(StatusCode::OK, ui::accuracy_page(&summary, viewer.as_ref()))
        }
        Err(_) => viewer_html_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            ui::accuracy_error_page(viewer.as_ref()),
        ),
    }
}

async fn api_verdict_accuracy(State(state): State<Arc<AppState>>) -> Response {
    let interval = verdict_accuracy::interval_secs_from_env();
    match state.verdict_accuracy.list().await {
        Ok(entries) => Json(verdict_accuracy::summary_json(&entries, interval)).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "error": "verdict_accuracy_unavailable",
                "message": "Could not read the verdict accuracy log."
            })),
        )
            .into_response(),
    }
}

async fn api_waitlist(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let now = accounts::now_unix();
    let ip = client_ip(&headers, remote);
    if !state.waitlist.try_acquire(&ip, now) {
        let mut resp = (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "rate_limited",
                "message": "Too many waitlist requests from this address. Please try again later."
            })),
        )
            .into_response();
        resp.headers_mut()
            .insert("retry-after", HeaderValue::from_static("60"));
        return resp;
    }
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut fields: HashMap<String, String> = HashMap::new();
    if content_type.to_ascii_lowercase().contains("application/json") {
        match serde_json::from_slice::<Value>(&body) {
            Ok(Value::Object(map)) => {
                for (k, v) in map {
                    if v.is_null() {
                        continue;
                    }
                    match v.as_str() {
                        Some(s) => {
                            fields.insert(k, s.to_string());
                        }
                        None if matches!(
                            k.as_str(),
                            "email" | "intent" | "gpu" | "variant" | "provider"
                        ) =>
                        {
                            return (
                                StatusCode::BAD_REQUEST,
                                Json(json!({
                                    "error": "invalid_body",
                                    "message": "Fields email, intent, gpu, variant, and provider must be strings."
                                })),
                            )
                                .into_response();
                        }
                        None => {}
                    }
                }
            }
            _ => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": "invalid_body",
                        "message": "Send a JSON object with an email field."
                    })),
                )
                    .into_response();
            }
        }
    } else {
        fields = parse_form_body(&body);
    }

    let intent = fields
        .get("intent")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| waitlist::WAITLIST_INTENT.to_string());
    if intent != waitlist::WAITLIST_INTENT {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "invalid_intent",
                "message": "Only the price_alert waitlist intent is accepted."
            })),
        )
            .into_response();
    }

    let email_raw = fields.get("email").map(String::as_str).unwrap_or("");
    let email = match accounts::validate_email(email_raw) {
        Ok(e) => e,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_email", "message": msg})),
            )
                .into_response();
        }
    };

    let gpu = match waitlist::clean_context(fields.get("gpu").map(String::as_str)) {
        Ok(v) => v,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_context", "message": msg})),
            )
                .into_response();
        }
    };
    let variant = match waitlist::clean_context(fields.get("variant").map(String::as_str)) {
        Ok(v) => v,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_context", "message": msg})),
            )
                .into_response();
        }
    };
    let provider = match waitlist::clean_context(fields.get("provider").map(String::as_str)) {
        Ok(v) => v,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_context", "message": msg})),
            )
                .into_response();
        }
    };

    let record = match waitlist::new_record(email, intent.clone(), gpu.clone(), variant.clone(), provider.clone()) {
        Ok(r) => r,
        Err(_) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error": "waitlist_unavailable", "message": "Could not generate a secure record identifier. Please try again later."})),
            )
                .into_response();
        }
    };
    match state.waitlist.append_if_new(record).await {
        Ok(appended) => {
            analytics::capture(
                "waitlist_join",
                json!({
                    "intent": intent,
                    "gpu": gpu,
                    "variant": variant,
                    "provider": provider,
                    "alreadyRegistered": !appended
                }),
            );
            let message = if appended {
                "You are on the price-alert waitlist. Alerts are not live yet — no emails will be sent until they launch."
            } else {
                "This email is already on the price-alert waitlist for that context. Alerts are not live yet — no emails will be sent until they launch."
            };
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "alreadyRegistered": !appended,
                    "intent": intent,
                    "alertsLive": false,
                    "message": message
                })),
            )
                .into_response()
        }
        Err(_err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "error": "waitlist_unavailable",
                "message": "Could not save your waitlist entry. Please try again later."
            })),
        )
            .into_response(),
    }
}

async fn preview_partial(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    headers: axum::http::HeaderMap,
) -> Response {
    let uid = match request_user_id(&state, &headers).await {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    let (code, html, info) = run_preview_fragment(&state, raw_query.as_deref()).await;
    if let Some((params, comp)) = &info {
        record_preview_side_effects(&state, uid.as_deref(), params, comp).await;
    }
    (code, Html(html)).into_response()
}

async fn account_dashboard_view(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let Some(session) = current_session(&state, &headers).await else {
        return redirect_see_other("/login?next=%2Fdashboard", vec![]);
    };
    render_account_dashboard(&state, &session, StatusCode::OK, None, None, None, false, false)
        .await
}

#[allow(clippy::too_many_arguments)]
async fn render_account_dashboard(
    state: &AppState,
    session: &accounts::Session,
    status: StatusCode,
    created_key: Option<String>,
    notice: Option<String>,
    error: Option<String>,
    is_https_req: bool,
    _fresh_csrf: bool,
) -> Response {
    let Some(user) = state.accounts.get_user(&session.user_id).await else {
        return redirect_see_other(
            "/login?next=%2Fdashboard",
            vec![session_cookie_header("", is_https_req, 0)],
        );
    };
    let usage = state.accounts.usage_for(&user.id).await;
    let api_keys = state.accounts.list_api_keys(&user.id).await;
    let watch_items = state.accounts.watchlist_for(&user.id).await;
    let pairs: Vec<(String, String)> = watch_items
        .iter()
        .map(|w| (w.gpu.clone(), w.variant.clone()))
        .collect();
    let comparisons = state.quote_cache.compare_many(&pairs, 168).await;
    let mut watchlist = Vec::new();
    for (item, (_, _, comp)) in watch_items.into_iter().zip(comparisons) {
        let first = comp
            .get("quotes")
            .and_then(Value::as_array)
            .and_then(|q| q.first());
        let cheapest_provider = first
            .and_then(|r| r.get("provider"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let price_per_hour_usd = first
            .and_then(|r| r.get("pricePerHourUsd"))
            .and_then(Value::as_f64);
        watchlist.push(ui::WatchlistRow {
            item,
            cheapest_provider,
            price_per_hour_usd,
        });
    }
    let history = state.accounts.quote_history_for(&user.id).await;
    let receipt_ids = state.accounts.receipt_ids_for(&user.id).await;
    let (receipts, receipts_unavailable) = match state.store.list().await {
        Ok(all) => (
            all.into_iter()
                .filter(|r| receipt_ids.contains(&r.id))
                .collect::<Vec<_>>(),
            false,
        ),
        Err(err) => {
            eprintln!("failed to read receipts for account dashboard: {err}");
            (Vec::new(), true)
        }
    };
    let live_feed = live::build_live_feed(
        &state.quote_cache,
        &state.fixings,
        &state.store,
        &state.activity,
    )
    .await;
    let html = ui::account_dashboard_page(&ui::AccountPageData {
        user,
        csrf_token: session.csrf_token.clone(),
        usage,
        api_keys,
        watchlist,
        history,
        receipts,
        receipts_unavailable,
        created_key,
        notice,
        error,
        live_feed,
    });
    html_auth_response(status, html, vec![])
}

async fn require_post_session(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    form: &HashMap<String, String>,
) -> Result<accounts::Session, Response> {
    let Some(session) = current_session(state, headers).await else {
        return Err(redirect_see_other("/login?next=%2Fdashboard", vec![]));
    };
    if !csrf_valid(headers, form, Some(&session)) {
        return Err(forbidden_response());
    }
    Ok(session)
}

async fn signup_get(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    headers: axum::http::HeaderMap,
) -> Response {
    if current_session(&state, &headers).await.is_some() {
        let next = accounts::safe_next_path(query_param(raw_query.as_deref(), "next").as_deref());
        return redirect_see_other(&next, vec![]);
    }
    let Ok((_session, csrf, needs_cookie)) = csrf_context(&state, &headers).await else {
        return randomness_unavailable_html();
    };
    let next = accounts::safe_next_path(query_param(raw_query.as_deref(), "next").as_deref());
    let html = ui::auth_form_page(&ui::AuthFormSpec {
        is_signup: true,
        csrf_token: &csrf,
        error: None,
        email_value: "",
        next: &next,
        viewer: None,
    });
    let mut cookies = Vec::new();
    if needs_cookie {
        cookies.push(build_cookie(accounts::CSRF_COOKIE, &csrf, 3600, true, is_https(&headers)));
    }
    html_auth_response(StatusCode::OK, html, cookies)
}

async fn signup_post(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let now = accounts::now_unix();
    let ip = client_ip(&headers, remote);
    let rl_key = format!("signup-ip:{ip}");
    let Ok((_sess, csrf_token, needs_cookie)) = csrf_context(&state, &headers).await else {
        return randomness_unavailable_html();
    };
    let session_for_check = current_session(&state, &headers).await;
    let mut base_cookies = Vec::new();
    if needs_cookie {
        base_cookies.push(build_cookie(accounts::CSRF_COOKIE, &csrf_token, 3600, true, is_https(&headers)));
    }
    if !state
        .signup_limiter
        .try_record(&rl_key, now, SIGNUP_RATE_MAX, SIGNUP_RATE_WINDOW_SECS)
    {
        let html = ui::auth_form_page(&ui::AuthFormSpec {
            is_signup: true,
            csrf_token: &csrf_token,
            error: Some("Too many signup attempts from this address. Please try again later."),
            email_value: "",
            next: "/dashboard",
            viewer: None,
        });
        return html_auth_response(StatusCode::TOO_MANY_REQUESTS, html, base_cookies);
    }

    if !csrf_valid(&headers, &form, session_for_check.as_ref()) {
        return forbidden_response();
    }
    let email_raw = form.get("email").map(String::as_str).unwrap_or("");
    let password = form.get("password").map(String::as_str).unwrap_or("");
    let next = accounts::safe_next_path(form.get("next").map(String::as_str));

    if accounts::validate_email(email_raw).is_err() {
        let html = ui::auth_form_page(&ui::AuthFormSpec {
            is_signup: true,
            csrf_token: &csrf_token,
            error: Some("Enter a valid email address, such as you@example.com."),
            email_value: email_raw,
            next: &next,
            viewer: None,
        });
        return html_auth_response(StatusCode::BAD_REQUEST, html, base_cookies);
    }
    if let Err(msg) = accounts::validate_password(password) {
        let msg = if msg.is_empty() { "Password must be at least 10 characters." } else { msg.as_str() };
        let html = ui::auth_form_page(&ui::AuthFormSpec {
            is_signup: true,
            csrf_token: &csrf_token,
            error: Some(msg),
            email_value: email_raw,
            next: &next,
            viewer: None,
        });
        return html_auth_response(StatusCode::BAD_REQUEST, html, base_cookies);
    }

    match state.accounts.signup(email_raw, password).await {
        Ok(user) => {
            match state.accounts.create_session(&user.id).await {
                Ok((raw_token, _)) => {
                    let secure = is_https(&headers);
                    redirect_see_other(&next, vec![session_cookie_header(&raw_token, secure, accounts::SESSION_TTL_SECS)])
                }
                Err(_) => {
                    let html = ui::auth_form_page(&ui::AuthFormSpec {
                        is_signup: true,
                        csrf_token: &csrf_token,
                        error: Some("Account created, but starting a session failed. Please log in."),
                        email_value: email_raw,
                        next: &next,
                        viewer: None,
                    });
                    html_auth_response(StatusCode::INTERNAL_SERVER_ERROR, html, base_cookies)
                }
            }
        }
        Err("duplicate_email") => {
            let html = ui::auth_form_page(&ui::AuthFormSpec {
                is_signup: true,
                csrf_token: &csrf_token,
                error: Some("This email and password combination could not create a new account. The email may already be registered — try logging in or use a different email."),
                email_value: email_raw,
                next: &next,
                viewer: None,
            });
            html_auth_response(StatusCode::CONFLICT, html, base_cookies)
        }
        Err(_) => {
            let html = ui::auth_form_page(&ui::AuthFormSpec {
                is_signup: true,
                csrf_token: &csrf_token,
                error: Some("We could not create your account with those details. Check your email and password and try again."),
                email_value: email_raw,
                next: &next,
                viewer: None,
            });
            html_auth_response(StatusCode::BAD_REQUEST, html, base_cookies)
        }
    }
}

async fn login_get(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    headers: axum::http::HeaderMap,
) -> Response {
    if current_session(&state, &headers).await.is_some() {
        let next = accounts::safe_next_path(query_param(raw_query.as_deref(), "next").as_deref());
        return redirect_see_other(&next, vec![]);
    }
    let Ok((_session, csrf, needs_cookie)) = csrf_context(&state, &headers).await else {
        return randomness_unavailable_html();
    };
    let next = accounts::safe_next_path(query_param(raw_query.as_deref(), "next").as_deref());
    let html = ui::auth_form_page(&ui::AuthFormSpec {
        is_signup: false,
        csrf_token: &csrf,
        error: None,
        email_value: "",
        next: &next,
        viewer: None,
    });
    let mut cookies = Vec::new();
    if needs_cookie {
        cookies.push(build_cookie(accounts::CSRF_COOKIE, &csrf, 3600, true, is_https(&headers)));
    }
    html_auth_response(StatusCode::OK, html, cookies)
}

const GENERIC_LOGIN_ERROR: &str = "Invalid email or password.";
const GENERIC_RATE_ERROR: &str = "Too many login attempts. Please wait a few minutes and try again.";

async fn login_post(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let session_for_check = current_session(&state, &headers).await;
    let Ok((_s, csrf_token, needs_cookie)) = csrf_context(&state, &headers).await else {
        return randomness_unavailable_html();
    };
    let mut base_cookies = Vec::new();
    if needs_cookie {
        base_cookies.push(build_cookie(accounts::CSRF_COOKIE, &csrf_token, 3600, true, is_https(&headers)));
    }
    if !csrf_valid(&headers, &form, session_for_check.as_ref()) {
        return forbidden_response();
    }
    let email_raw = form.get("email").map(String::as_str).unwrap_or("");
    let password = form.get("password").map(String::as_str).unwrap_or("");
    let next = accounts::safe_next_path(form.get("next").map(String::as_str));
    let now = accounts::now_unix();
    let rl_key = format!("login:{}|{}", accounts::normalize_email(email_raw), client_ip(&headers, remote));

    if !state.login_limiter.try_record(&rl_key, now, 10, 900) {
        let html = ui::auth_form_page(&ui::AuthFormSpec {
            is_signup: false,
            csrf_token: &csrf_token,
            error: Some(GENERIC_RATE_ERROR),
            email_value: email_raw,
            next: &next,
            viewer: None,
        });
        let mut resp = html_auth_response(StatusCode::TOO_MANY_REQUESTS, html, base_cookies);
        resp.headers_mut()
            .insert("retry-after", HeaderValue::from_static("60"));
        return resp;
    }

    match state.accounts.verify_login(email_raw, password).await {
        Some(user) => {
            state.login_limiter.clear(&rl_key);
            let old_raw = if session_for_check.is_some() {
                cookie_value(&headers, accounts::SESSION_COOKIE)
            } else {
                None
            };
            match state.accounts.create_session(&user.id).await {
                Ok((raw_token, _)) => {
                    if let Some(old) = old_raw {
                        if state.accounts.delete_session(&old).await.is_err() {
                            // Fail closed: do not report a successful rotation if the
                            // old session could not be revoked. Drop the unused new
                            // session and keep the old one valid so retry works.
                            let _ = state.accounts.delete_session(&raw_token).await;
                            let html = ui::auth_form_page(&ui::AuthFormSpec {
                                is_signup: false,
                                csrf_token: &csrf_token,
                                error: Some("Login could not rotate your existing session. Please try again."),
                                email_value: email_raw,
                                next: &next,
                                viewer: None,
                            });
                            return html_auth_response(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                html,
                                base_cookies,
                            );
                        }
                    }
                    let secure = is_https(&headers);
                    redirect_see_other(&next, vec![session_cookie_header(&raw_token, secure, accounts::SESSION_TTL_SECS)])
                }
                Err(_) => {
                    let html = ui::auth_form_page(&ui::AuthFormSpec {
                        is_signup: false,
                        csrf_token: &csrf_token,
                        error: Some("Login is temporarily unavailable. Please try again."),
                        email_value: email_raw,
                        next: &next,
                        viewer: None,
                    });
                    html_auth_response(StatusCode::INTERNAL_SERVER_ERROR, html, base_cookies)
                }
            }
        }
        None => {
            let html = ui::auth_form_page(&ui::AuthFormSpec {
                is_signup: false,
                csrf_token: &csrf_token,
                error: Some(GENERIC_LOGIN_ERROR),
                email_value: email_raw,
                next: &next,
                viewer: None,
            });
            html_auth_response(StatusCode::UNAUTHORIZED, html, base_cookies)
        }
    }
}

async fn logout_post(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let session = current_session(&state, &headers).await;
    if let Some(sess) = &session {
        if !csrf_valid(&headers, &form, Some(sess)) {
            return forbidden_response();
        }
    }
    if let Some(raw_token) = cookie_value(&headers, accounts::SESSION_COOKIE) {
        if state.accounts.delete_session(&raw_token).await.is_err() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>500 — RackCite</title></head><body style=\"background:#050607;color:#F3F5F8;font-family:sans-serif;padding:40px\"><h1>Logout failed</h1><p>The server could not revoke your session, so you are still signed in. No success was reported; please try again.</p><p><a style=\"color:#A3E635\" href=\"/dashboard\">Dashboard</a></p></body></html>"),
            )
                .into_response();
        }
    }
    redirect_see_other(
        "/",
        vec![session_cookie_header("", is_https(&headers), 0)],
    )
}

async fn logout_get() -> Response {
    redirect_see_other("/", vec![])
}

async fn api_keys_create(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let session = match require_post_session(&state, &headers, &form).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let name = form.get("name").map(String::as_str).unwrap_or("");
    let secure = is_https(&headers);
    match state.accounts.create_api_key(&session.user_id, name).await {
        Ok((raw_key, _)) => {
            render_account_dashboard(
                &state,
                &session,
                StatusCode::OK,
                Some(raw_key),
                Some("API key created. Copy it now — it will not be shown again.".to_string()),
                None,
                secure,
                false,
            )
            .await
        }
        Err(msg) => {
            render_account_dashboard(
                &state,
                &session,
                StatusCode::BAD_REQUEST,
                None,
                None,
                Some(msg),
                secure,
                false,
            )
            .await
        }
    }
}

async fn api_keys_revoke(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let session = match require_post_session(&state, &headers, &form).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if form.get("confirm").map(String::as_str) != Some("yes") {
        return render_account_dashboard(
            &state,
            &session,
            StatusCode::BAD_REQUEST,
            None,
            None,
            Some("Confirm the revocation checkbox before revoking an API key.".to_string()),
            is_https(&headers),
            false,
        )
        .await;
    }
    let key_id = form.get("key_id").map(String::as_str).unwrap_or("");
    match state.accounts.revoke_api_key(&session.user_id, key_id).await {
        Ok(true) => redirect_see_other("/dashboard", vec![]),
        Ok(false) => redirect_see_other("/dashboard", vec![]),
        Err(_) => render_account_dashboard(
            &state,
            &session,
            StatusCode::INTERNAL_SERVER_ERROR,
            None,
            None,
            Some("Could not revoke the API key. Try again.".to_string()),
            is_https(&headers),
            false,
        )
        .await,
    }
}

async fn watchlist_add(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let session = match require_post_session(&state, &headers, &form).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let gpu = form.get("gpu").map(String::as_str).unwrap_or("");
    let variant = form.get("variant").map(String::as_str).unwrap_or("");
    let target = form.get("target_price").map(String::as_str).unwrap_or("");
    match state.accounts.add_watchlist(&session.user_id, gpu, variant, target).await {
        Ok(_) => redirect_see_other("/dashboard", vec![]),
        Err(msg) => {
            render_account_dashboard(
                &state,
                &session,
                StatusCode::BAD_REQUEST,
                None,
                None,
                Some(msg),
                is_https(&headers),
                false,
            )
            .await
        }
    }
}

async fn watchlist_remove(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let form = parse_form_body(&body);
    let session = match require_post_session(&state, &headers, &form).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let item_id = form.get("item_id").map(String::as_str).unwrap_or("");
    let _ = state.accounts.remove_watchlist(&session.user_id, item_id).await;
    redirect_see_other("/dashboard", vec![])
}

async fn fixing_view(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let (viewer, _) = page_viewer(&state, &headers).await;
    let interval_secs = fixing::fixing_interval_secs_from_env();
    match state.fixings.list().await {
        Ok(entries) => {
            let chain_valid = fixing::verify_chain(&entries);
            viewer_html_response(
                StatusCode::OK,
                ui::fixing_page(
                    &entries,
                    chain_valid,
                    interval_secs,
                    viewer.as_ref(),
                    &Value::Null,
                ),
            )
        }
        Err(err) => {
            eprintln!("fixing history read failed: {err}");
            viewer_html_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                ui::fixing_error_page(interval_secs, viewer.as_ref()),
            )
        }
    }
}

async fn api_fixing_latest(State(state): State<Arc<AppState>>) -> Response {
    match state.fixings.list().await {
        Ok(entries) => {
            let chain_valid = fixing::verify_chain(&entries);
            let latest = entries.last().map(fixing::entry_scope_json);
            let first_at = entries.first().map(|e| e.recorded_at.clone());
            (
                [(CACHE_CONTROL, HeaderValue::from_static("no-cache"))],
                Json(json!({
                    "latest": latest,
                    "chainValid": chain_valid,
                    "count": entries.len(),
                    "historyBeginsAt": first_at,
                    "intervalSecs": fixing::fixing_interval_secs_from_env(),
                    "hashAlgorithm": "sha256",
                    "scope": fixing::scope_summary(&entries),
                    "note": "Fixings attempt every catalog variant (50); variants with no comparable quote at fixing time are absent from that entry and never invented or carried forward. Earlier entries cover the 6 top variants. Fixing history begins when this server first records a snapshot; earlier market history is never backfilled or invented. Entries beyond the 500-entry cap are dropped as a sliding window; retained entries still verify internally and each prevHash links to the prior hash.",
                })),
            )
                .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "fixing_unavailable", "message": err})),
        )
            .into_response(),
    }
}

async fn api_fixing_history(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let limit = query_param(raw_query.as_deref(), "limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, fixing::MAX_FIXING_ENTRIES);
    match state.fixings.list().await {
        Ok(entries) => {
            let chain_valid = fixing::verify_chain(&entries);
            let total = entries.len();
            let start = total.saturating_sub(limit);
            let slice: Vec<Value> = entries[start..]
                .iter()
                .map(fixing::entry_scope_json)
                .collect();
            let first_at = entries.first().map(|e| e.recorded_at.clone());
            (
                [(CACHE_CONTROL, HeaderValue::from_static("no-cache"))],
                Json(json!({
                    "fixings": slice,
                    "count": slice.len(),
                    "totalEntries": total,
                    "chainValid": chain_valid,
                    "historyBeginsAt": first_at,
                    "scope": fixing::scope_summary(&entries),
                })),
            )
                .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "fixing_unavailable", "message": err})),
        )
            .into_response(),
    }
}

async fn api_live_feed(State(state): State<Arc<AppState>>) -> Response {
    let feed = live::build_live_feed(
        &state.quote_cache,
        &state.fixings,
        &state.store,
        &state.activity,
    )
    .await;
    (
        [(CACHE_CONTROL, HeaderValue::from_static("no-cache"))],
        Json(feed),
    )
        .into_response()
}

async fn perks_page(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let status = combined_status_json(&state.gateway_cfg, &state.snapshot_store).await;
    let accuracy = inference::accuracy_report();
    let (viewer, _) = page_viewer(&state, &headers).await;
    viewer_html_response(
        StatusCode::OK,
        ui::perks_page(&status, &accuracy, viewer.as_ref()),
    )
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
            "providers".to_string(),
            compare::provider_freshness_json(accounts::now_unix()),
        );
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


pub(crate) const CONTACT_EMAIL: &str = "hello@sieralabs.com";
pub(crate) const CONTACT_URL: &str = "https://rackcite.sieralabs.com";

async fn llms_txt() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!(
            "# RackCite\n\nCheapest comparable GPU rental quote, every row sourced and timestamped. Same variant, same billing mode; non-comparable rows rejected with reasons.\n\n- Public preview console (no login needed): https://rackcite.sieralabs.com/console\n- Free verdict preview API: GET https://rackcite.sieralabs.com/api/preview?gpu=H100&variant=SXM&hours=168 (optional X-API-Key or Bearer rc_... header attributes usage to your account; never bypasses payment)\n- Free replay with passages+hashes: GET https://rackcite.sieralabs.com/api/replay\n- Catalog (39 models / 50 variants): GET https://rackcite.sieralabs.com/api/catalog\n- Provider freshness (per-provider sourceType live-api/curated, row counts, newest/oldest checkedAt, labelled/excluded counts derived at request time from data/quotes.json; curated providers include Lambda, Hyperstack and Shadeform; live RunPod Secure/Community and Vast.ai): GET https://rackcite.sieralabs.com/status (providers) and https://rackcite.sieralabs.com/docs#freshness\n- Pricing (honest tiers; no subscription): https://rackcite.sieralabs.com/pricing (paid verdict 0.02 USDC per call via x402; price-alert waitlist is not live yet)\n- Paid full cited ranking: GET https://rackcite.sieralabs.com/api/quote?gpu=H100&variant=SXM&hours=168&billing=on-demand (x402 v2 exact, 0.02 USDC, two rails: Monad eip155:143 primary, Base eip155:8453 second; unpaid returns HTTP 402 with two accepts entries). Settled output is the comparison JSON (quotes[], rejectedQuotes[], cheapestProvider, savingsVsMostExpensiveUsd, freshness, freshLiveRowCount, notes) plus a receipt; full schema in /openapi.json (QuoteResponse).\n- Live market board JSON (15s polling): GET https://rackcite.sieralabs.com/api/live/feed\n- Fixing history (full catalog: all 50 variants attempted per hourly snapshot; variants with no comparable quote are absent; earlier entries cover 6 top variants and exact first full-catalog entry time is derived as scope.firstFullScopeEntryAt): page https://rackcite.sieralabs.com/fixing, JSON https://rackcite.sieralabs.com/api/fixing and /api/fixing/history?limit=50\n- Verdict accuracy log (all 50 catalog variants at 168h on-demand; legacy H100 SXM history retained; per-variant and per-provider breakdowns with n, small-sample labelled; starts from zero, hash-chained): page https://rackcite.sieralabs.com/accuracy, JSON https://rackcite.sieralabs.com/api/verdict-accuracy (distinct from /api/accuracy inference accuracy)\n- Account dashboard (login required): https://rackcite.sieralabs.com/dashboard (login /login, signup /signup, POST /logout; CSRF _csrf required on POST forms)\n- SDK clients in repository: clients/typescript (TypeScript client) and clients/python (stdlib-only Python client)\n- MCP (JSON-RPC tools/list, tools/call): POST https://rackcite.sieralabs.com/mcp (tools: gpu_catalog, preview_verdict, replay_example, quote_challenge, rackcite_fixing, rackcite_live)\n- x402 discovery: GET https://rackcite.sieralabs.com/.well-known/x402\n- OpenAPI: GET https://rackcite.sieralabs.com/openapi.json\n- Docs: https://rackcite.sieralabs.com/docs\n- Contact: {email} · {url}\n",
            email = CONTACT_EMAIL,
            url = CONTACT_URL
        ),
    )
}
/// Public 402 Index domain-claim verification hash (hash only; the raw
/// verification token is never committed, logged, or served).
pub const DEFAULT_402INDEX_VERIFY_HASH: &str =
    "8a4986756a59dd025da3e085873e642f043f55934e4855afa22f71395160303d";

fn index402_verify_body() -> String {
    std::env::var("402INDEX_VERIFY_HASH")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_402INDEX_VERIFY_HASH.to_string())
}

async fn index402_verify_txt() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "text/plain; charset=utf-8")],
        index402_verify_body(),
    )
}

async fn well_known_x402(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let monad = state.cfg.payment_requirements_for(NETWORK).unwrap_or(Value::Null);
    let base = state.cfg.payment_requirements_for(BASE_NETWORK).unwrap_or(Value::Null);
    Json(json!({
        "x402Version": 2,
        "service": "RackCite",
        "description": "Cheapest comparable GPU quote, cited",
        "resources": [
            {
                "resource": "https://rackcite.sieralabs.com/api/quote",
                "method": "GET",
                "scheme": "exact",
                "network": NETWORK,
                "asset": USDC_ASSET,
                "amount": state.cfg.price_atomic,
                "priceUsdc": "0.02",
                "payTo": state.cfg.pay_to,
                "role": "primary",
                "facilitatorUrl": state.cfg.facilitator_url
            },
            {
                "resource": "https://rackcite.sieralabs.com/api/quote",
                "method": "GET",
                "scheme": "exact",
                "network": BASE_NETWORK,
                "asset": BASE_USDC_ASSET,
                "amount": state.cfg.price_atomic,
                "priceUsdc": "0.02",
                "payTo": state.cfg.pay_to,
                "role": "secondary",
                "facilitatorUrl": state.cfg.facilitator_url_base
            }
        ],
        "accepts": [monad, base],
        "primaryNetwork": NETWORK,
        "secondaryNetwork": BASE_NETWORK,
        "contact": {
            "name": "RackCite",
            "email": CONTACT_EMAIL,
            "url": CONTACT_URL
        },
        "contactEmail": CONTACT_EMAIL,
        "free": ["/api/preview", "/api/replay", "/api/catalog", "/llms.txt", "/openapi.json"],
        "mcp": "https://rackcite.sieralabs.com/mcp"
    }))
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
        "tools": ["gpu_catalog", "preview_verdict", "replay_example", "quote_challenge", "rackcite_fixing", "rackcite_live"],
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
            {"name":"quote_challenge","description":"Paid full cited ranking via x402 0.02 USDC; returns unpaid 402 challenge terms with two accepts entries (Monad eip155:143 primary, Base eip155:8453 second); payment happens over HTTP GET /api/quote","inputSchema":{"type":"object","properties":{"gpu":{"type":"string"},"variant":{"type":"string"},"hours":{"type":"integer"}},"required":["gpu"]}},
            {"name":"rackcite_fixing","description":"Latest hash-chained fixing snapshot, chain verification status, and recent fixing history (free)","inputSchema":{"type":"object","properties":{"limit":{"type":"integer"}}}},
            {"name":"rackcite_live","description":"Live market board feed: real cheapest ticker rows, counters, recent real activity, and fixing summary (free)","inputSchema":{"type":"object","properties":{}}}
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
                "quote_challenge" => {
                    let monad = state.cfg.payment_requirements_for(NETWORK).unwrap_or(Value::Null);
                    let base = state.cfg.payment_requirements_for(BASE_NETWORK).unwrap_or(Value::Null);
                    json!({
                        "x402Version": 2,
                        "accepts": [monad, base],
                        "primaryNetwork": NETWORK,
                        "secondaryNetwork": BASE_NETWORK,
                        "network": NETWORK,
                        "asset": USDC_ASSET,
                        "amount": state.cfg.price_atomic,
                        "priceUsdc": "0.02",
                        "payTo": state.cfg.pay_to,
                        "resource": "https://rackcite.sieralabs.com/api/quote",
                        "note": "Call GET /api/quote unpaid for HTTP 402 PAYMENT-REQUIRED (accepts: Monad eip155:143 first, Base eip155:8453 second), then retry with PAYMENT-SIGNATURE. No Base settlement is claimed until one is recorded."
                    })
                    .to_string()
                }
                "rackcite_fixing" | "fixing" => {
                    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 50) as usize;
                    match state.fixings.list().await {
                        Ok(entries) => {
                            let chain_valid = fixing::verify_chain(&entries);
                            let start = entries.len().saturating_sub(limit);
                            let recent: Vec<Value> = entries[start..]
                                .iter()
                                .map(fixing::entry_scope_json)
                                .collect();
                            let latest = entries.last().map(fixing::entry_scope_json);
                            json!({"chainValid": chain_valid, "count": entries.len(), "historyBeginsAt": entries.first().map(|e| e.recorded_at.clone()), "recent": recent, "latest": latest, "scope": fixing::scope_summary(&entries)}).to_string()
                        }
                        Err(err) => json!({"error":"fixing_unavailable","message":err}).to_string(),
                    }
                }
                "rackcite_live" | "live_feed" => live::build_live_feed(&state.quote_cache, &state.fixings, &state.store, &state.activity).await.to_string(),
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

async fn preview(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    headers: axum::http::HeaderMap,
) -> Response {
    let uid = match request_user_id(&state, &headers).await {
        Ok(u) => u,
        Err(resp) => return resp,
    };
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
    let comparison = state
        .quote_cache
        .compare(&params.gpu, &params.variant, params.hours)
        .await;
    record_preview_side_effects(&state, uid.as_deref(), &params, &comparison).await;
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
        "notes": "liveProviders lists live API mappings only (RunPod Secure/Community are emitted only where RunPod offers that cloud for the model; Vast.ai requires a gpu_name mapping and a memory-matching verified listing). curatedProviders lists providers with a sourced snapshot row in data/quotes.json for that exact gpu+variant: Lambda (lambda.com/pricing 1x GPU rows, or gateway-refreshed H100), Hyperstack (direct provider 1x on-demand per-GPU pages), and Shadeform (public marketplace API 1x on-demand instance-type rows, hourly_price in cents/hr). Variants with neither live mapping (GH200 standard, A10 standard, A100 PCIe-40GB) are curated-only (Lambda, plus Shadeform where listed); models without live or sourced curated rows may return an empty quotes array rather than an invented price. Per-provider freshness is in GET /status under providers."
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

    let freshness = first
        .and_then(|row| row.get("freshness"))
        .cloned()
        .unwrap_or(Value::Null);
    let preview_quotes: Vec<Value> = first
        .map(|row| {
            vec![json!({
                "provider": row.get("provider").cloned().unwrap_or(Value::Null),
                "pricePerHourUsd": row.get("pricePerHourUsd").cloned().unwrap_or(Value::Null),
                "totalUsd": row.get("totalUsd").cloned().unwrap_or(Value::Null),
                "checkedAt": row.get("checkedAt").cloned().unwrap_or(Value::Null),
                "sourceType": row.get("sourceType").cloned().unwrap_or(Value::Null),
                "comparable": row.get("comparable").cloned().unwrap_or(json!(true)),
                "freshness": freshness.clone(),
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
        "Paid GET /api/quote unlocks full sourced detail for 0.02 USDC (20000 atomic units) via x402 v2 on Monad eip155:143 (primary) or Base eip155:8453 (second rail, same payTo and price).".to_string(),
        "Freshness SLA: live-api rows older than 60 minutes are stale and excluded from ranking/verdict; curated rows are labelled curated with their checked date and excluded entirely after 30 days. Paid /api/quote refuses with no_fresh_live_rows when no fresh live-api row exists.".to_string(),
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
            "freshness": freshness,
        },
        "cheapestProvider": cheapest_provider,
        "savingsVsMostExpensiveUsd": savings_usd,
        "freshness": freshness,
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
                let (viewer, _) = page_viewer(&state, &headers).await;
                viewer_html_response(
                    StatusCode::OK,
                    ui::receipts_page(&receipts, &state.cfg.price_atomic, viewer.as_ref()),
                )
            }
            Err(err) => {
                eprintln!("failed to read receipts: {err}");
                let (viewer, _) = page_viewer(&state, &headers).await;
                viewer_html_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ui::receipts_error_page(viewer.as_ref()),
                )
            }
        }
    };
    // Representation depends on Accept and the HTML branch varies by session
    // cookie. ?format= is part of the URL.
    resp.headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept, Cookie"));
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
    // 402 challenges/payment failures must never be cached or replayed by a proxy.
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

enum ExistingPaymentState {
    Settled(Receipt),
    Pending,
    InFlight(Receipt),
}

fn existing_payment_state(existing: &[Receipt], key: &str) -> Option<ExistingPaymentState> {
    let matching: Vec<&Receipt> = existing
        .iter()
        .filter(|r| r.idempotency_key.as_deref() == Some(key))
        .collect();
    if matching.is_empty() {
        return None;
    }
    if let Some(settled) = matching.iter().find(|r| r.status == "settled") {
        return Some(ExistingPaymentState::Settled((*settled).clone()));
    }
    if matching.iter().any(|r| {
        r.status.starts_with("settlement_pending") || r.status.starts_with("settlement_unknown")
    }) {
        return Some(ExistingPaymentState::Pending);
    }
    Some(ExistingPaymentState::InFlight((*matching[0]).clone()))
}

fn replay_conflict_response(network: &str, receipt: &Receipt) -> Response {
    let charged = receipt.status == "settled";
    let message = if charged {
        "This payment payload was already settled on this network. No second settlement was attempted; check /receipts."
    } else {
        "This payment payload is already recorded or in progress on this network. No second settlement was attempted; check /receipts."
    };
    let tx_hash = if receipt.tx_hash.is_empty() {
        Value::Null
    } else {
        Value::String(receipt.tx_hash.clone())
    };
    (
        StatusCode::CONFLICT,
        Json(json!({
            "error": "payment_replay_detected",
            "message": message,
            "network": network,
            "status": receipt.status,
            "settlementAttempted": true,
            "charged": charged,
            "receiptId": receipt.id,
            "txHash": tx_hash
        })),
    )
        .into_response()
}

async fn quote(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    uri: Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    let uid = match request_user_id(&state, &headers).await {
        Ok(u) => u,
        Err(resp) => return resp,
    };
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

    let signature_header = headers
        .get("payment-signature")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            headers
                .get("x-payment")
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.trim().is_empty())
        });
    let Some(signature_header) = signature_header else {
        analytics::capture("quote_challenge_402", json!({"gpu": params.gpu, "variant": params.variant, "billing": params.billing, "hours": params.hours}));
        if let Some(uid) = &uid {
            state.accounts.record_usage(uid, accounts::UsageKind::QuoteChallenge, &params.gpu, &params.variant, params.hours, None, None, None).await;
        }
        state.activity.record("quote-challenge", Some(&params.gpu), Some(&params.variant)).await;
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

    // Route by the payment payload's network (Monad primary, Base second).
    // Unsupported networks and requirement mismatches fail closed before any
    // facilitator call; nothing is verified, settled, or served.
    let payment_network = match x402::payload_network(&payment_payload) {
        Some(n) => n,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "unsupported_network",
                    "message": "PAYMENT-SIGNATURE payload is missing a supported network (expected eip155:143 or eip155:8453)."
                })),
            )
                .into_response();
        }
    };
    let requirements = match state.cfg.payment_requirements_for(&payment_network) {
        Some(r) => r,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "unsupported_network",
                    "message": format!("Unsupported payment network {payment_network}; supported networks are eip155:143 (Monad, primary) and eip155:8453 (Base)."),
                    "supportedNetworks": [NETWORK, BASE_NETWORK]
                })),
            )
                .into_response();
        }
    };
    if let Err(msg) = x402::validate_payment_payload(&payment_payload, &requirements) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "payment_requirements_mismatch",
                "message": msg
            })),
        )
            .into_response();
    }
    let facilitator_url = state
        .cfg
        .facilitator_url_for(&payment_network)
        .unwrap_or(state.cfg.facilitator_url.as_str())
        .to_string();
    let facilitator = Facilitator::new(
        state.http_client.clone(),
        &facilitator_url,
        Duration::from_secs(state.cfg.facilitator_timeout_secs),
    );

    // Network-scoped replay/idempotency guard: settled/in-flight payloads are
    // rejected before verify. Pending/unknown attempts are allowed through so
    // the identical body can be re-submitted to reconcile (PayAI idempotency).
    let idempotency_key = x402::payment_idempotency_key(&payment_network, &payment_payload);
    let mut had_pending_attempt = false;
    match state.store.list().await {
        Ok(existing) => match existing_payment_state(&existing, &idempotency_key) {
            Some(ExistingPaymentState::Settled(receipt))
            | Some(ExistingPaymentState::InFlight(receipt)) => {
                return replay_conflict_response(&payment_network, &receipt);
            }
            Some(ExistingPaymentState::Pending) => {
                had_pending_attempt = true;
            }
            None => {}
        },
        Err(err) => {
            eprintln!("failed to read receipts for replay check: {err}");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": "receipts_unavailable",
                    "message": "Could not check payment replay state; no settlement was attempted."
                })),
            )
                .into_response();
        }
    }

    // Step 1: verify via facilitator. Fail closed on any error or rejection.
    // A pending/unknown prior attempt is reconciled by re-submitting the exact
    // same payload directly to /settle (PayAI settlement recovery), so /verify
    // is skipped: the original attempt already passed verify, and re-verifying
    // can fail once the first attempt has consumed the authorization nonce.
    let verify_result = if had_pending_attempt {
        Value::Null
    } else {
        match facilitator.verify(&payment_payload, &requirements).await {
            Ok(reply) if reply.status == 200 && x402::verify_succeeded(&reply.body) => reply.body,
            Ok(reply) => {
                let reason = if reply.status == 200 {
                    x402::verify_failure_reason(&reply.body)
                } else {
                    let body_reason = x402::verify_failure_reason(&reply.body);
                    if body_reason != "Payment verification failed" {
                        body_reason
                    } else {
                        format!("Payment verification unavailable (facilitator HTTP {})", reply.status)
                    }
                };
                if let Some(uid) = &uid {
                    state.accounts.record_usage(uid, accounts::UsageKind::QuoteChallenge, &params.gpu, &params.variant, params.hours, None, None, None).await;
                }
                let denied = state.cfg.challenge(&resource_url, &reason);
                return payment_required_response(denied);
            }
            Err(err) => {
                eprintln!("facilitator verify error: {err}");
                if let Some(uid) = &uid {
                    state.accounts.record_usage(uid, accounts::UsageKind::QuoteChallenge, &params.gpu, &params.variant, params.hours, None, None, None).await;
                }
                let denied = state.cfg.challenge(
                    &resource_url,
                    "Payment verification unavailable; payment required",
                );
                return payment_required_response(denied);
            }
        }
    };

    // Compute comparison before settling so a failure never charges without data.
    let comparison =
        crate::compare::compare_quotes(&params.gpu, params.hours, &params.variant, &params.billing)
            .await;

    // Freshness SLA: a paid verdict requires at least one fresh live-api row.
    // Refuse explicitly here, before settlement: facilitator.verify only checks
    // the payment signature, so no payment is charged when we return this error.
    if !crate::compare::comparison_has_fresh_live_row(&comparison) {
        analytics::capture(
            "quote_refused_no_fresh_live_rows",
            json!({
                "gpu": params.gpu,
                "variant": params.variant,
                "billing": params.billing,
                "hours": params.hours
            }),
        );
        state
            .activity
            .record("quote-refused-stale", Some(&params.gpu), Some(&params.variant))
            .await;
        let message = if had_pending_attempt {
            format!(
                "Paid verdict refused: no live-api price row fresher than 60 minutes is available for {} {} {}. No new settlement was attempted; an earlier settlement attempt is recorded in /receipts for reconciliation.",
                params.gpu, params.variant, params.billing
            )
        } else {
            format!(
                "Paid verdict refused: no live-api price row fresher than 60 minutes is available for {} {} {}. No settlement was attempted and no payment was charged. The free preview still shows labelled curated rows when available.",
                params.gpu, params.variant, params.billing
            )
        };
        let refused = json!({
            "error": "no_fresh_live_rows",
            "code": "no_fresh_live_rows",
            "message": message,
            "gpu": params.gpu,
            "variant": params.variant,
            "billing": params.billing,
            "hours": params.hours,
            "freshLiveRowCount": 0,
            "charged": false,
            "settlementAttempted": had_pending_attempt,
            "freshness": comparison.get("freshness").cloned().unwrap_or(Value::Null),
        });
        return (StatusCode::SERVICE_UNAVAILABLE, Json(refused)).into_response();
    }

    // Atomically reserve the network-scoped idempotency key before settling.
    // Concurrent identical payloads cannot both reach /settle; a pending or
    // unknown prior attempt is reconciled in place instead of falsely 409ing.
    // Mint the receipt record ID from OS CSPRNG before settlement so a
    // randomness failure never panics or substitutes weak IDs after money moves.
    let receipt_id_error = || {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "error": "receipts_unavailable",
                "message": "Could not allocate a secure receipt identifier. No settlement was attempted.",
                "charged": false,
                "settlementAttempted": false
            })),
        )
            .into_response()
    };
    let attempt_id = match new_receipt_id() {
        Ok(id) => id,
        Err(_) => return receipt_id_error(),
    };
    let attempt = Receipt {
        id: attempt_id.clone(),
        tx_hash: String::new(),
        payer: x402::extract_payer(&verify_result, &verify_result, &payment_payload),
        amount: state.cfg.price_atomic.clone(),
        network: payment_network.clone(),
        asset: requirements["asset"].as_str().unwrap_or("").to_string(),
        resource: resource_url.clone(),
        settled_at: rfc3339_now(),
        status: "settlement_attempted".to_string(),
        idempotency_key: Some(idempotency_key.clone()),
    };
    let active_attempt = match state.store.claim_settlement(attempt).await {
        Ok(SettlementClaim::Reserved(receipt)) | Ok(SettlementClaim::Reconcile(receipt)) => receipt,
        Ok(SettlementClaim::Settled(receipt)) | Ok(SettlementClaim::InProgress(receipt)) => {
            return replay_conflict_response(&payment_network, &receipt);
        }
        Err(err) => {
            eprintln!("failed to reserve settlement attempt: {err}");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": "receipts_unavailable",
                    "message": "Could not reserve payment replay state; no settlement was attempted.",
                    "charged": false,
                    "settlementAttempted": false
                })),
            )
                .into_response();
        }
    };
    let attempt_id = active_attempt.id.clone();

    // Step 2: settle via facilitator. Fail closed on any error or non-success.
    let settle_reply = match facilitator.settle(&payment_payload, &requirements).await {
        Ok(reply) => reply,
        Err(err) => {
            eprintln!("facilitator settle error: {err}");
            let unknown = Receipt {
                payer: x402::extract_payer(&Value::Null, &verify_result, &payment_payload),
                settled_at: rfc3339_now(),
                status: format!("settlement_unknown:{attempt_id}"),
                ..active_attempt.clone()
            };
            if let Err(e) = state.store.update_by_id(&attempt_id, unknown).await {
                eprintln!("failed to record unknown settlement {attempt_id}: {e}");
            }
            let denied = state.cfg.challenge(
                &resource_url,
                &format!("Settlement outcome unknown; attempt {attempt_id} recorded for reconciliation, retry the identical PAYMENT-SIGNATURE payload or check /receipts"),
            );
            return payment_required_response(denied);
        }
    };

    let settle_status = settle_reply.status;
    let settle_body = settle_reply.body;
    let success_status = (200..300).contains(&settle_status);
    if !(success_status && x402::settle_succeeded(&settle_body)) {
        let reason = x402::settle_failure_reason(&settle_body);
        let tx = settle_body
            .get("transaction")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let pending_reason = reason == "settlement_pending"
            || reason.contains("pending")
            || reason == "duplicate_settlement"
            || reason.contains("duplicate_settlement");
        let transient_http = settle_status == 429 || settle_status >= 500;
        let success_without_tx = success_status
            && settle_body.get("success").and_then(Value::as_bool) == Some(true);
        if pending_reason || transient_http || success_without_tx {
            let status_label = if pending_reason || success_without_tx {
                format!("settlement_pending:{attempt_id}")
            } else {
                format!("settlement_unknown:{attempt_id}")
            };
            let updated = Receipt {
                tx_hash: if tx.is_empty() {
                    active_attempt.tx_hash.clone()
                } else {
                    tx
                },
                payer: x402::extract_payer(&settle_body, &verify_result, &payment_payload),
                settled_at: rfc3339_now(),
                status: status_label,
                ..active_attempt.clone()
            };
            if let Err(e) = state.store.update_by_id(&attempt_id, updated).await {
                eprintln!("failed to record pending/unknown settlement {attempt_id}: {e}");
            }
            let detail = if reason.is_empty() {
                format!("HTTP {settle_status}")
            } else {
                reason
            };
            let denied = state.cfg.challenge(
                &resource_url,
                &format!("Settlement pending or outcome unknown ({detail}); attempt {attempt_id} recorded. Retry the identical PAYMENT-SIGNATURE payload to reconcile or check /receipts; do not create a new payment."),
            );
            return payment_required_response(denied);
        }
        // Definitive clean failure: nothing moved, release the reservation so
        // the same payload can be retried instead of being replay-blocked.
        if let Err(e) = state.store.remove_by_id(&attempt_id).await {
            eprintln!("failed to clear clean settlement failure {attempt_id}: {e}");
        }
        let denied = state.cfg.challenge(&resource_url, &reason);
        return payment_required_response(denied);
    }

    let mut receipt = Receipt {
        id: attempt_id.clone(),
        tx_hash: settle_body["transaction"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        payer: x402::extract_payer(&settle_body, &verify_result, &payment_payload),
        amount: state.cfg.price_atomic.clone(),
        network: payment_network.clone(),
        asset: requirements["asset"].as_str().unwrap_or("").to_string(),
        resource: resource_url.clone(),
        settled_at: rfc3339_now(),
        status: "settled".to_string(),
        idempotency_key: Some(idempotency_key.clone()),
    };

    if let Err(err) = state.store.update_by_id(&attempt_id, receipt.clone()).await {
        // Settlement already succeeded on-chain; still deliver paid data and
        // keep a settled record if possible.
        eprintln!("failed to persist settled receipt {attempt_id}: {err}");
        match new_receipt_id() {
            Ok(fallback_id) => {
                let fallback = Receipt {
                    id: fallback_id,
                    ..receipt.clone()
                };
                match state.store.add(fallback.clone()).await {
                    Ok(_) => receipt = fallback,
                    Err(e2) => eprintln!("failed to append settled receipt fallback: {e2}"),
                }
            }
            Err(_) => eprintln!("could not allocate fallback receipt id; delivering with unpersisted receipt {}", receipt.id),
        }
    }
    if let Some(uid) = &uid {
        state.accounts.link_receipt(&receipt.id, uid).await;
        let first = comparison.get("quotes").and_then(Value::as_array).and_then(|q| q.first());
        let prov = first.and_then(|r| r.get("provider")).and_then(Value::as_str).map(str::to_string);
        let price = first.and_then(|r| r.get("pricePerHourUsd")).and_then(Value::as_f64);
        let total = first.and_then(|r| r.get("totalUsd")).and_then(Value::as_f64);
        state.accounts.record_usage(uid, accounts::UsageKind::QuotePaid, &params.gpu, &params.variant, params.hours, prov, price, total).await;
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

    let settle_response = x402::settle_response_with_network(&settle_body, &payment_network);
    let encoded_settle = encode_base64_json(&settle_response);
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
    let mut spec = build_openapi_base();
    apply_dashboard_openapi(&mut spec);
    spec
}

fn apply_dashboard_openapi(spec: &mut Value) {
    let error_content = json!({
        "application/json": { "schema": { "$ref": "#/components/schemas/Error" } }
    });
    spec["paths"]["/dashboard"] = json!({
        "get": {
            "summary": "Authenticated account dashboard (HTML)",
            "description": "Requires a rackcite_session cookie. Unauthenticated requests redirect 303 to /login?next=/dashboard. Shows email, member since, usage counters (preview, quote challenge 402, paid quote), API key create (full rc_live_... key shown once, only SHA-256 stored) and revoke, watchlist with current cheapest verdict and target delta, quote history, and account-linked receipts. Live market board included.",
            "responses": {
                "200": html_response("Authenticated account dashboard HTML"),
                "303": { "description": "Redirect to /login?next=/dashboard when unauthenticated" }
            }
        }
    });
    spec["paths"]["/.well-known/402index-verify.txt"] = json!({
        "get": {
            "summary": "402 Index domain verification file",
            "description": "Returns the public 402 Index domain-claim verification hash as the entire text/plain body (env override 402INDEX_VERIFY_HASH; live default serves the real hash). Unknown /.well-known/* paths still return 404.",
            "responses": {
                "200": { "description": "Verification hash text/plain", "content": { "text/plain": { "schema": { "type": "string" } } } }
            }
        }
    });
    spec["paths"]["/accuracy"] = json!({
        "get": {
            "summary": "Verdict-accuracy log (HTML)",
            "description": "Periodic snapshot of the quoted cheapest verdict and later recheck of the same query for all 50 catalog variants at 168h on-demand (variants with no comparable quote are not snapshotted; legacy H100 SXM history remains valid and counted), shown from real logged records only with per-variant and per-provider breakdowns (n shown with every percentage; smallSample for n<5). Hash-chained append-only log; honest empty state until the first snapshot/recheck pair exists. Distinct from /api/accuracy (inference parser/model accuracy).",
            "responses": {
                "200": html_response("Verdict-accuracy log page (empty state or records with counts and accuracy)"),
                "500": html_response("verdict_accuracy_unavailable error page")
            }
        }
    });
    spec["paths"]["/api/verdict-accuracy"] = json!({
        "get": {
            "summary": "Verdict-accuracy log JSON",
            "description": "Returns {kind:'verdict_accuracy', distinctFrom, chainAlgorithm:'sha256', chainValid, snapshotCount, recheckCount, holdsCount, accuracy (null until at least one recheck; holdsCount/recheckCount), accuracyPct, smallSample, pendingSnapshotCount, resolvedSnapshotCount, historyBeginsAt, intervalSecs, scope{catalogVariantCount,scopeVariantCount,billing,hours,variantsWithSnapshots,variantsWithRechecks,firstFullScopeAt,legacyQuery,note}, byVariant[{gpu,variant,billing,hours,snapshotCount,recheckCount,holdsCount,pendingCount,accuracy,accuracyPct,smallSample}], byProvider[{provider,quotedSnapshotCount,resolvedCount,holdsCount,recheckCheapestCount,accuracy,accuracyPct,smallSample,insufficientSample}], records[], note}. Scope is all 50 catalog variants at 168h on-demand; variants with no comparable quote are not snapshotted. Legacy H100 SXM history remains valid and counted; firstFullScopeAt is derived from stored records (null until a non-legacy snapshot exists). Each record has id, kind (snapshot|recheck), recordedAt, gpu, variant, billing, hours, provider, pricePerHourUsd, totalUsd, checkedAt, sourceType, freshness, snapshotId, stillHolds, recheckProvider, recheckPricePerHourUsd, priceDeltaUsd, prevHash, hash. History starts from zero with no backfill; per-variant/per-provider accuracy is null when n=0 and smallSample marks n<5.",
            "responses": {
                "200": { "description": "Verdict accuracy summary and hash-chained records" },
                "500": { "description": "verdict_accuracy_unavailable", "content": error_content }
            }
        }
    });
    spec["paths"]["/pricing"] = json!({
        "get": {
            "summary": "Honest pricing page (HTML)",
            "description": "Free limited preview; full verdict 0.02 USDC per call via x402 (pay-per-call, no subscription); price alerts are a waitlist and not live yet. No checkout or subscription.",
            "responses": { "200": html_response("Pricing page with waitlist form") }
        }
    });
    spec["paths"]["/api/waitlist"] = json!({
        "post": {
            "summary": "Join the price-alert waitlist",
            "description": "Accepts JSON or form-encoded body with email (server-side validated), intent=price_alert (default), and optional gpu/variant/provider context. Appends an append-only JSONL record to WAITLIST_FILE (mode 0600). Per-IP rate limit: 5 requests per 10 minutes. Duplicate email+context returns ok:true, alreadyRegistered:true without appending. Emails are never logged and there is no GET listing endpoint (GET returns 405 Method Not Allowed). Price alerts are not live yet; no emails are sent.",
            "requestBody": { "required": true, "content": { "application/json": { "schema": { "type": "object", "required": ["email"], "properties": { "email": { "type": "string", "format": "email" }, "intent": { "type": "string", "enum": ["price_alert"] }, "gpu": { "type": "string" }, "variant": { "type": "string" }, "provider": { "type": "string" } } } }, "application/x-www-form-urlencoded": { "schema": { "type": "object", "required": ["email"], "properties": { "email": { "type": "string" }, "intent": { "type": "string" }, "gpu": { "type": "string" }, "variant": { "type": "string" }, "provider": { "type": "string" } } } } } },
            "responses": {
                "200": { "description": "{ok:true, alreadyRegistered, intent, alertsLive:false, message}" },
                "400": { "description": "invalid_email / invalid_context / invalid_intent / invalid_body", "content": error_content },
                "429": { "description": "rate_limited (Retry-After: 60)", "content": error_content },
                "500": { "description": "waitlist_unavailable", "content": error_content }
            }
        }
    });
    spec["paths"]["/console"] = json!({
        "get": {
            "summary": "Public limited preview console (no login needed)",
            "description": "Public preview console form GET target. Runs the same comparison engine as paid /api/quote and renders the real cheapest comparable verdict (limited:true): cheapest provider, hourly price, total, savings vs most expensive, comparable and rejected counts, checkedAt, and sourceType, while full ranking, other provider prices, source URLs, passages, and hashes stay locked. Includes the live market board. HTTP 400 with rendered error panel on invalid parameters.",
            "parameters": quote_parameters_schema(),
            "responses": {
                "200": html_response("HTML console with the real limited cheapest verdict and locked items list"),
                "400": html_response("HTML console with rendered invalid_parameters error panel")
            }
        }
    });
    if let Some(paths) = spec["paths"].as_object_mut() {
        paths.remove("/perks");
        paths.insert("/login".to_string(), json!({
            "get": { "summary": "Login form (sets rackcite_csrf cookie)", "parameters": [{"name":"next","in":"query","required":false,"schema":{"type":"string"}}], "responses": { "200": html_response("HTML login form") } },
            "post": { "summary": "Authenticate email + password", "description": "Requires _csrf double-submit token matching rackcite_csrf cookie. Generic 401 message for wrong password and unknown email alike. Rate limit: 10 failed attempts per email+IP in 15 min -> 429 (in-memory per instance).", "responses": { "303": { "description": "Sets HttpOnly rackcite_session cookie and redirects to next (default /dashboard)" }, "401": html_response("Generic invalid credentials page"), "403": html_response("Missing or invalid CSRF token"), "429": html_response("Rate limited") } }
        }));
        paths.insert("/signup".to_string(), json!({
            "get": { "summary": "Signup form (sets rackcite_csrf cookie)", "responses": { "200": html_response("HTML signup form") } },
            "post": { "summary": "Create account (Argon2 password hash) and start session", "description": "Email shape validation, password >= 10 chars. Duplicate emails return a generic 409 message. In-memory IP rate limit (20 attempts/hour) -> 429.", "responses": { "303": { "description": "Creates session and redirects to dashboard" }, "400": html_response("Validation error"), "403": html_response("CSRF failure"), "409": html_response("Duplicate/generic conflict"), "429": html_response("Rate limited") } }
        }));
        paths.insert("/logout".to_string(), json!({
            "post": { "summary": "Delete server-side session and clear cookie", "responses": { "303": { "description": "Redirect to /" }, "403": html_response("CSRF failure") } },
            "get": { "summary": "Safe redirect without mutating session state", "responses": { "303": { "description": "Redirect to /" } } }
        }));
        let csrf_post = |summary: &str| json!({
            "post": { "summary": summary, "security": [{"sessionCookie": []}], "responses": { "200": html_response("Dashboard result page"), "303": { "description": "Redirect to /dashboard" }, "400": html_response("Validation or confirmation error"), "403": html_response("Missing/bad CSRF or unauthenticated") } }
        });
        paths.insert("/dashboard/api-keys".to_string(), csrf_post("Create named API key (rc_live_... shown once on returned page)"));
        paths.insert("/dashboard/api-keys/revoke".to_string(), csrf_post("Revoke own API key (requires confirm=yes)"));
        paths.insert("/dashboard/watchlist".to_string(), csrf_post("Add watchlist item (gpu, variant, target_price > 0 USD/hour)"));
        paths.insert("/dashboard/watchlist/remove".to_string(), csrf_post("Remove own watchlist item by item_id"));
        paths.insert("/fixing".to_string(), json!({
            "get": { "summary": "Hash-chained fixing history HTML page", "responses": { "200": html_response("Full-catalog dated fixing rows, hash/prevHash, H100 SXM sparkline, derived scope/full-catalog-since note, history-begins note") } }
        }));
        paths.insert("/api/fixing".to_string(), json!({
            "get": { "summary": "Latest fixing snapshot and SHA-256 chain verification", "responses": { "200": { "description": "{latest, chainValid, count, historyBeginsAt, intervalSecs, hashAlgorithm, scope, note}. Each fixing attempts all 50 catalog variants; variants with no comparable quote are absent. latest/fixings add derived variantCount, catalogVariantCount, absentVariantCount, fullScope. scope carries catalogVariantCount, earlierScopeVariantCount, firstFullScopeEntryAt (derived from stored entries; null until a full-catalog entry exists), entriesBeforeFullScope, latestVariantCount, latestAbsentVariantCount, latestCoveragePct. Stored row/entry fields and hash semantics are unchanged; legacy 6-variant entries verify identically." } } }
        }));
        paths.insert("/api/fixing/history".to_string(), json!({
            "get": { "summary": "Dated fixing history entries", "parameters": [{"name":"limit","in":"query","required":false,"schema":{"type":"integer","minimum":1,"maximum":500,"default":50}}], "responses": { "200": { "description": "{fixings, count, totalEntries, chainValid, historyBeginsAt, scope}. Each fixing entry includes derived variantCount, catalogVariantCount, absentVariantCount, fullScope; scope.firstFullScopeEntryAt is derived from stored entries. Entries older than the 500-entry cap are dropped as a sliding window; retained entries still verify internally." } } }
        }));
        paths.insert("/api/live/feed".to_string(), json!({
            "get": { "summary": "Live market board JSON feed (15s client polling)", "description": "generatedAt, ticker[] (real cheapest comparable verdict per top variant with nullable deltaVsPrevFixingPct), counters{catalogModels,catalogVariants,comparableQuotes,providers,rejected}, real-only activity[] (no PII), fixing summary and H100 SXM fixingSparkline. Comparison results cached up to 60s so polling never hammers providers. Clients poll every 15s while visible/on screen rather than SSE so Traefik never holds idle streams.", "responses": { "200": { "description": "Live feed JSON" } } }
        }));
    }
    if let Some(comp) = spec["components"].as_object_mut() {
        comp.insert("securitySchemes".to_string(), json!({
            "apiKey": { "type": "apiKey", "in": "header", "name": "X-API-Key", "description": "Account API key (rc_live_...). Also accepted as Authorization: Bearer rc_... . Optional on /api/preview and /api/quote: identifies the account for usage/history/receipt linking. Never bypasses x402 payment. Presented invalid/revoked key returns 401." },
            "bearerApiKey": { "type": "http", "scheme": "bearer", "bearerFormat": "rc_live_...", "description": "Alternative Authorization: Bearer rc_live_... API key header" },
            "sessionCookie": { "type": "apiKey", "in": "cookie", "name": "rackcite_session", "description": "HttpOnly session cookie (7-day TTL, SHA-256 hash stored server-side only)" }
        }));
    }
    for p in ["/api/preview", "/api/quote"] {
        spec["paths"][p]["get"]["security"] = json!([{"apiKey": []}, {"bearerApiKey": []}, {}]);
    }
}

fn build_openapi_base() -> Value {
    let error_content = json!({
        "application/json": { "schema": { "$ref": "#/components/schemas/Error" } }
    });
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "RackCite API",
            "version": "1.0.0",
            "description": "Sourced, comparable GPU rental quotes across a multi-model catalog (H100, H200, B200, A100, RTX 4090 and more) paid via x402 (0.02 USDC on Monad mainnet eip155:143 primary; Base mainnet eip155:8453 second rail, same payTo and price), plus server-rendered HTML UI routes.",
            "contact": {
                "name": "RackCite",
                "email": CONTACT_EMAIL,
                "url": CONTACT_URL,
            },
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
                    "description": "Runs the same comparison engine as paid GET /api/quote and returns limited:true and redacted:false. Exposes the real cheapest comparable verdict plus at most one quotes row (only provider, pricePerHourUsd, totalUsd, checkedAt, sourceType, comparable, freshness). Full ranking, other provider prices, sourceUrl, sourcePassage, snapshotHash and rejectedQuotes detail are locked and omitted as keys. When no comparable quote exists, verdict price fields are null and quotes is empty. Freshness SLA: live-api rows older than 60 minutes (3600s) are stale and excluded from ranking/verdict; curated rows are labelled curated with checkedDate (older than 7 days still labelled curated with checked date) and excluded entirely after 30 days (2592000s). Every verdict/row carries freshness {status: fresh|stale|curated, ageSeconds, thresholdSeconds, sourceType: live-api|curated, checkedAt, checkedDate}; for curated rows thresholdSeconds is the 7-day label threshold and maxAgeSeconds is the 30-day exclusion limit.",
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
                    "description": "Returns {gpus:[{gpu, variants:[{variant, memoryGb, liveProviders, curatedProviders}]}], count, variantCount, notes} for all catalog GPUs and variants. liveProviders lists live RunPod/Vast.ai API mappings; curatedProviders lists sourced snapshot providers for that exact gpu+variant: Lambda (curated snapshots or gateway-refreshed H100), Hyperstack (direct provider 1x on-demand per-GPU pages), and Shadeform (public marketplace API 1x on-demand instance types).",
                    "responses": { "200": { "description": "GPU catalog JSON with variants, memoryGb, and mapped live providers" } }
                }
            },
            "/api/quote": {
                "get": {
                    "summary": "Comparable sourced GPU quote comparison (x402 v2 paid)", "x-payment-info": {"protocol":"x402","version":2,"scheme":"exact","network":"eip155:143","networks":["eip155:143","eip155:8453"],"primaryNetwork":"eip155:143","secondaryNetwork":"eip155:8453","asset":"USDC","amount":"20000","priceUsdc":"0.02","discovery":"/.well-known/x402","accepts":[{"scheme":"exact","network":"eip155:143","asset":"0x754704Bc059F8C67012fEd69BC8A327a5aafb603","amount":"20000","payTo":"0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D","extra":{"name":"USDC","version":"2"}},{"scheme":"exact","network":"eip155:8453","asset":"0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913","amount":"20000","payTo":"0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D","extra":{"name":"USD Coin","version":"2"}}]},
                    "description": "Current sourced comparison for any catalog gpu/variant (live RunPod Secure/Community gated by cloud flags, live Vast.ai cheapest verified RAM-matched listing, Lambda curated snapshots, and gateway evidence where refreshed). Each accepted and rejected row includes sourcePassage, sourcePassageKind, snapshotHash (SHA-256 of provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage), snapshotHashAlgorithm, and freshness {status, ageSeconds, thresholdSeconds, sourceType, checkedAt, checkedDate}. Freshness SLA: live-api rows older than 60 minutes are stale and excluded from ranking/verdict; curated rows are labelled curated with checked date and excluded after 30 days. If no fresh live-api row exists, the paid verdict is explicitly refused with HTTP 503 {error:no_fresh_live_rows, charged:false}: the payment signature was verified but settlement was never called, so no payment is charged (settlementAttempted is false, except true when reconciling an earlier pending/unknown attempt). Two x402 rails: unpaid 402 challenge accepts exactly two entries, Monad eip155:143 first (primary) and Base eip155:8453 second, both exact, 0.02 USDC (20000 atomic units), same EVM payTo. The server routes by the payment payload network, validates asset/amount/payTo/network before calling the per-network facilitator, and fails closed on mismatch, unsupported network, facilitator error, or timeout. Receipts record network and txHash; replay/idempotency keys are network-scoped and reserved atomically before /settle. A settled or in-flight duplicate returns 409 payment_replay_detected (settlementAttempted:true, charged/status reflect the recorded state) with no second settlement; a definitive clean settle failure releases the reservation so the same payload can retry; settlement_pending/timeout/5xx keeps a settlement_pending:<id> or settlement_unknown:<id> record and an identical PAYMENT-SIGNATURE retry re-submits the identical body directly to /settle (without a second /verify) to reconcile instead of returning 409. Legacy X-PAYMENT is accepted as a fallback request header. 402 responses carry Cache-Control: no-store. PAYMENT-RESPONSE always decodes with the selected network (fallback added when the facilitator omits it). Verify/settle facilitator calls use FACILITATOR_TIMEOUT_SECS (default 120s). No Base settlement is claimed until one is recorded. Variants must belong to the selected gpu; default variant is per-GPU (H100 defaults to SXM).",
                    "parameters": quote_parameters_schema(),
                    "responses": {
                        "200": {
                            "description": "Paid comparison with sourcePassage, snapshotHash, freshness and settlement receipt",
                            "headers": { "PAYMENT-RESPONSE": { "description": "Base64-encoded x402 settle result JSON (success, transaction, network, payer); network falls back to the selected rail", "schema": { "type": "string" } } },
                            "content": { "application/json": { "schema": { "$ref": "#/components/schemas/QuoteResponse" } } },
                        },
                        "400": { "description": "Invalid query parameters (invalid_parameters), malformed PAYMENT-SIGNATURE (invalid_payment_signature), unsupported_network, or payment_requirements_mismatch (x402Version/type/network/scheme/asset/amount/payTo/EIP-712 extra mismatch); no verify/settle is attempted on mismatch", "content": error_content },
                        "409": { "description": "payment_replay_detected: the same payment payload is already settled or in flight on this network; no second settlement is attempted. Body settlementAttempted/charged/status reflect the recorded state. Pending/unknown attempts are reconciled via identical-body retry instead of 409.", "content": error_content },
                        "402": {
                            "description": "x402 payment required (or payment failed verification/settlement; fails closed)",
                            "headers": { "PAYMENT-REQUIRED": { "description": "Base64-encoded payment requirements", "schema": { "type": "string" } }, "Cache-Control": { "description": "Always no-store for 402 responses", "schema": { "type": "string", "const": "no-store" } } },
                            "content": { "application/json": { "schema": { "type": "object", "required": ["x402Version", "error", "resource", "accepts"], "properties": { "x402Version": { "type": "integer" }, "error": { "type": "string" }, "resource": { "type": "object" }, "accepts": { "type": "array", "items": { "type": "object" } } } } } },
                        },
                        "503": {
                            "description": "Explicit paid refusal when no fresh live-api row exists (no_fresh_live_rows) or when a secure receipt identifier cannot be allocated (receipts_unavailable). No new settlement is called by this request, so no payment is charged (facilitator.verify is a non-charging signature check). For a reconcile retry of an earlier pending/unknown attempt, settlementAttempted is true because that earlier attempt remains recorded.",
                            "content": { "application/json": { "schema": { "anyOf": [
                                { "type": "object", "required": ["error", "code", "charged", "settlementAttempted"], "properties": { "error": { "type": "string", "const": "no_fresh_live_rows" }, "code": { "type": "string", "const": "no_fresh_live_rows" }, "message": { "type": "string" }, "charged": { "type": "boolean", "const": false }, "settlementAttempted": { "type": "boolean", "description": "false unless an earlier pending/unknown settlement attempt exists for this payload" }, "freshness": { "anyOf": [{ "$ref": "#/components/schemas/Freshness" }, { "type": "null" }] } } },
                                { "type": "object", "required": ["error", "charged", "settlementAttempted"], "properties": { "error": { "type": "string", "const": "receipts_unavailable" }, "message": { "type": "string" }, "charged": { "type": "boolean", "const": false }, "settlementAttempted": { "type": "boolean", "const": false } } }
                            ] } } }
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
            "/status": { "get": { "summary": "Integration, RPC perk, inference, and research-gateway snapshot status", "description": "Additive provider freshness object under providers: per-provider sourceType (live-api when a request-time live fetch exists, else curated), liveFetch, rowCount, curatedRowCount, variantCount, newestCheckedAt, oldestCheckedAt, labelledCuratedCount (>7d curated rows still included and labelled), excludedCount (rows excluded by the freshness SLA: curated >30d or stale live-api), freshnessState, plus freshnessSla and providerCount. Derived at request time from data/quotes.json metadata; never hardcoded counts or dates. Per-provider verdict accuracy is in /api/verdict-accuracy byProvider.", "responses": { "200": { "description": "Honest status from environment configuration (no secrets) plus additive providers freshness" } } } },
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
                        "requestId": { "type": ["string", "null"], "description": "Research-gateway request id when refreshed via gateway" },
                        "freshness": { "$ref": "#/components/schemas/Freshness" }
                    },
                    "required": ["provider", "gpu", "variant", "billing", "pricePerHourUsd", "totalUsd", "sourceUrl", "checkedAt", "sourceType", "sourcePassage", "sourcePassageKind", "snapshotHash", "snapshotHashAlgorithm", "comparable", "freshness"]
                },
                "QuoteResponse": {
                    "type": "object",
                    "description": "Paid GET /api/quote 200 response body: the full sourced comparison plus the settlement receipt returned with the response. The receipt is normally also written to /receipts, but delivery of paid data is not contingent on that write. Field-for-field match with compare::compare_quotes() plus the inserted receipt key.",
                    "properties": {
                        "gpu": { "type": "string", "example": "H100" },
                        "hours": { "type": "integer", "minimum": 1, "maximum": 8760, "example": 168 },
                        "variant": { "type": "string", "example": "SXM" },
                        "billing": { "type": "string", "example": "on-demand" },
                        "generatedAt": { "type": "string", "format": "date-time" },
                        "quotes": { "type": "array", "items": { "$ref": "#/components/schemas/Quote" }, "description": "Comparable rows ranked cheapest first; each carries sourceUrl, sourcePassage, snapshotHash, and freshness." },
                        "rejectedQuotes": { "type": "array", "items": { "$ref": "#/components/schemas/Quote" }, "description": "Non-comparable rows with comparable:false and rejectionReasons; never ranked." },
                        "cheapestProvider": { "type": ["string", "null"] },
                        "savingsVsMostExpensiveUsd": { "type": "number", "example": 480.48 },
                        "freshness": { "anyOf": [{ "$ref": "#/components/schemas/Freshness" }, { "type": "null" }], "description": "Freshness metadata for the cheapest comparable row" },
                        "freshLiveRowCount": { "type": "integer", "minimum": 0, "description": "Number of fresh live-api comparable rows (at least 1 for a paid 200 response)" },
                        "notes": { "type": "array", "items": { "type": "string" } },
                        "receipt": { "$ref": "#/components/schemas/Receipt" }
                    },
                    "required": ["gpu", "hours", "variant", "billing", "generatedAt", "quotes", "rejectedQuotes", "cheapestProvider", "savingsVsMostExpensiveUsd", "freshness", "freshLiveRowCount", "notes", "receipt"]
                },
                "Freshness": {
                    "type": "object",
                    "description": "Freshness SLA metadata. sourceType live-api covers stored live-api and gateway-evidence rows (60-minute threshold: fresh if ageSeconds <= thresholdSeconds, stale otherwise and excluded from ranking/verdict). sourceType curated rows have status curated, thresholdSeconds 604800 (7-day label threshold; older rows stay labelled curated with checkedDate) and maxAgeSeconds 2592000 (30-day exclusion limit).",
                    "properties": {
                        "status": { "type": "string", "enum": ["fresh", "stale", "curated"] },
                        "ageSeconds": { "type": "integer", "minimum": 0 },
                        "thresholdSeconds": { "type": "integer", "minimum": 0 },
                        "sourceType": { "type": "string", "enum": ["live-api", "curated"] },
                        "checkedAt": { "type": "string" },
                        "checkedDate": { "type": "string", "description": "YYYY-MM-DD date portion of checkedAt, shown for curated rows" },
                        "maxAgeSeconds": { "type": "integer", "description": "Present for curated rows: 30-day exclusion limit" }
                    },
                    "required": ["status", "ageSeconds", "thresholdSeconds", "sourceType", "checkedAt", "checkedDate"]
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
                        "comparable": { "type": "boolean" },
                        "freshness": { "$ref": "#/components/schemas/Freshness" }
                    },
                    "required": ["provider", "pricePerHourUsd", "totalUsd", "checkedAt", "sourceType", "comparable", "freshness"]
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
                        "sourceType": { "type": ["string", "null"] },
                        "freshness": { "anyOf": [{ "$ref": "#/components/schemas/Freshness" }, { "type": "null" }] }
                    },
                    "required": ["cheapestProvider", "pricePerHourUsd", "totalUsd", "savingsVsMostExpensiveUsd", "quoteCount", "rejectedCount", "checkedAt", "sourceType", "freshness"]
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
                        "freshness": { "anyOf": [{ "$ref": "#/components/schemas/Freshness" }, { "type": "null" }] },
                        "quotes": { "type": "array", "maxItems": 1, "items": { "$ref": "#/components/schemas/PreviewQuote" } },
                        "locked": { "type": "array", "items": { "type": "string" }, "example": ["full ranking", "other provider prices", "sourceUrl", "sourcePassage", "snapshotHash", "rejectedQuotes detail"] },
                        "notes": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["limited", "redacted", "gpu", "variant", "hours", "billing", "generatedAt", "verdict", "cheapestProvider", "savingsVsMostExpensiveUsd", "freshness", "quotes", "locked", "notes"]
                },
                "Receipt": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "txHash": { "type": "string", "description": "Transaction hash, or empty string until a transaction is known" },
                        "payer": { "type": ["string", "null"] },
                        "amount": { "type": "string", "example": DEFAULT_PRICE_ATOMIC },
                        "network": { "type": "string", "example": NETWORK, "description": "Settled rail network: eip155:143 (Monad primary) or eip155:8453 (Base second)" },
                        "asset": { "type": "string", "example": USDC_ASSET, "description": "USDC contract for the settled network (Base: 0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913)" },
                        "idempotencyKey": { "type": "string", "description": "Network-scoped replay key (<network>:<sha256>); omitted on legacy receipts" },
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
    fn client_ip_only_trusts_forwarded_for_from_private_or_loopback_proxy() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("203.0.113.9, 10.0.0.2"),
        );
        let loopback_proxy: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(client_ip(&headers, loopback_proxy), "203.0.113.9");
        let docker_proxy: SocketAddr = "172.18.0.2:4000".parse().unwrap();
        assert_eq!(client_ip(&headers, docker_proxy), "203.0.113.9");
        let public_peer: SocketAddr = "198.51.100.7:4000".parse().unwrap();
        assert_eq!(client_ip(&headers, public_peer), "198.51.100.7");
        let mut bad = axum::http::HeaderMap::new();
        bad.insert("x-forwarded-for", axum::http::HeaderValue::from_static("not-an-ip"));
        assert_eq!(client_ip(&bad, loopback_proxy), "127.0.0.1");
    }

    #[test]
    fn client_ip_parses_rightmost_untrusted_hop_and_rejects_malformed_chains() {
        let loopback_proxy: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        let mut h = axum::http::HeaderMap::new();
        // Leftmost attacker-chosen entry must not override the rightmost untrusted hop.
        h.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("198.51.100.200, 203.0.113.9, 10.0.0.2"),
        );
        assert_eq!(client_ip(&h, loopback_proxy), "203.0.113.9");

        // Multiple XFF header fields are concatenated in order before right-to-left parsing.
        let mut multi = axum::http::HeaderMap::new();
        multi.append("x-forwarded-for", axum::http::HeaderValue::from_static("198.51.100.1"));
        multi.append("x-forwarded-for", axum::http::HeaderValue::from_static("203.0.113.7, 10.0.0.2"));
        assert_eq!(client_ip(&multi, loopback_proxy), "203.0.113.7");

        // Any malformed or empty segment fails closed to the socket peer.
        for raw in ["not-an-ip, 203.0.113.9", "203.0.113.9,", "203.0.113.9, , 10.0.0.2", ""] {
            let mut bad = axum::http::HeaderMap::new();
            bad.insert("x-forwarded-for", axum::http::HeaderValue::from_str(raw).unwrap());
            assert_eq!(client_ip(&bad, loopback_proxy), "127.0.0.1", "raw={raw}");
        }

        // All-private chains fall back to the socket peer rather than rotating internal IPs.
        let mut private_chain = axum::http::HeaderMap::new();
        private_chain.insert("x-forwarded-for", axum::http::HeaderValue::from_static("10.1.1.1, 172.16.0.5"));
        assert_eq!(client_ip(&private_chain, loopback_proxy), "127.0.0.1");
    }

    #[tokio::test]
    async fn signup_limit_counts_successes_and_cannot_be_reset_or_spoofed() {
        let srv = spawn_test_server().await;
        let client = test_client();
        let client_ip_key = "signup-ip:203.0.113.50";

        // One successful signup must not clear prior attempts on the same IP key.
        assert!(srv.state.signup_limiter.try_record(
            client_ip_key,
            accounts::now_unix(),
            SIGNUP_RATE_MAX,
            SIGNUP_RATE_WINDOW_SECS
        ));
        let get = client
            .get(format!("{}/signup", srv.base))
            .header("x-forwarded-for", "203.0.113.50")
            .send()
            .await
            .unwrap();
        let csrf = set_cookie_value(&get, accounts::CSRF_COOKIE).unwrap();
        let body = format!(
            "_csrf={csrf}&email={}&password={}",
            url_encode_form("counter-check@example.org"),
            url_encode_form("correct-horse-battery-9")
        );
        let post = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .header("x-forwarded-for", "203.0.113.50")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(post.status(), 303);
        // Both the pre-existing attempt and the successful signup are counted:
        // the remaining budget is SIGNUP_RATE_MAX - 2 (it would be SIGNUP_RATE_MAX - 1
        // or the full MAX if success had cleared the key).
        // Fill the rest of the window budget directly so the next request hits the limit.
        for _ in 0..(SIGNUP_RATE_MAX - 2) {
            assert!(srv.state.signup_limiter.try_record(client_ip_key, accounts::now_unix(), SIGNUP_RATE_MAX, SIGNUP_RATE_WINDOW_SECS));
        }

        // Limit reached: same IP is 429 even when an attacker prepends fake leftmost XFF hops.
        for xff in ["203.0.113.50", "198.51.100.200, 203.0.113.50, 10.0.0.2"] {
            let resp = client
                .post(format!("{}/signup", srv.base))
                .header("content-type", "application/x-www-form-urlencoded")
                .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
                .header("x-forwarded-for", xff)
                .body(format!("_csrf={csrf}&email={}&password={}", url_encode_form("next@example.org"), url_encode_form("correct-horse-battery-9")))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 429, "xff={xff}");
        }

        // A different rightmost untrusted client IP still has its own budget.
        let other = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .header("x-forwarded-for", "203.0.113.51")
            .body(format!("_csrf={csrf}&email=bad&password=x"))
            .send()
            .await
            .unwrap();
        assert_eq!(other.status(), 400);
    }

    #[test]
    fn bearer_scheme_is_case_insensitive() {
        for value in ["Bearer rc_live_abc", "bearer rc_live_abc", "BEARER rc_live_abc"] {
            let mut h = axum::http::HeaderMap::new();
            h.insert(AUTHORIZATION, value.parse().unwrap());
            assert_eq!(presented_api_key(&h).as_deref(), Some("rc_live_abc"), "value={value}");
        }
        let mut h = axum::http::HeaderMap::new();
        h.insert(AUTHORIZATION, "Bearer RC_LIVE_ABC".parse().unwrap());
        assert_eq!(presented_api_key(&h), None);
    }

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
                    "requestId": "req_secret_alpha_999",
                    "freshness": {
                        "status": "fresh",
                        "ageSeconds": 60,
                        "thresholdSeconds": 3600,
                        "sourceType": "live-api",
                        "checkedAt": "2026-12-24T11:59:00Z",
                        "checkedDate": "2026-12-24"
                    }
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
            "freshness": {
                "status": "fresh",
                "ageSeconds": 60,
                "thresholdSeconds": 3600,
                "sourceType": "live-api",
                "checkedAt": "2026-12-24T11:59:00Z",
                "checkedDate": "2026-12-24"
            },
            "freshLiveRowCount": 1,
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
        assert_eq!(verdict["freshness"]["status"], "fresh");
        assert_eq!(verdict["freshness"]["sourceType"], "live-api");
        assert_eq!(verdict["freshness"]["ageSeconds"], 60);
        assert_eq!(verdict["freshness"]["thresholdSeconds"], 3600);
        assert_eq!(out["freshness"], verdict["freshness"]);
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
                "freshness",
                "pricePerHourUsd",
                "provider",
                "sourceType",
                "totalUsd"
            ]
        );
        assert_eq!(rows[0]["provider"], "AlphaCheapestFixture");
        assert_eq!(rows[0]["comparable"], true);
        assert_eq!(rows[0]["freshness"]["status"], "fresh");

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
            "freshness",
        ] {
            assert!(verdict[field].is_null(), "expected null verdict.{field}");
        }
        assert!(out["freshness"].is_null());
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
        assert_eq!(info["primaryNetwork"], "eip155:143");
        assert_eq!(info["secondaryNetwork"], "eip155:8453");
        assert_eq!(info["accepts"].as_array().unwrap().len(), 2);
        assert_eq!(info["accepts"][0]["network"], "eip155:143");
        assert_eq!(info["accepts"][1]["network"], "eip155:8453");
        assert_eq!(info["priceUsdc"], "0.02");
    }

    #[test]
    fn openapi_contact_and_quote_output_schema_match_real_payload() {
        let spec = build_openapi();
        assert_eq!(spec["info"]["contact"]["name"], "RackCite");
        assert_eq!(spec["info"]["contact"]["email"], CONTACT_EMAIL);
        assert_eq!(spec["info"]["contact"]["url"], CONTACT_URL);

        let resp200 = &spec["paths"]["/api/quote"]["get"]["responses"]["200"];
        assert!(resp200["headers"]["PAYMENT-RESPONSE"].is_object());
        assert_eq!(
            resp200["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/QuoteResponse"
        );
        let schema = &spec["components"]["schemas"]["QuoteResponse"];
        let props = schema["properties"].as_object().expect("QuoteResponse properties");
        let required: Vec<&str> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let expected = [
            "gpu",
            "hours",
            "variant",
            "billing",
            "generatedAt",
            "quotes",
            "rejectedQuotes",
            "cheapestProvider",
            "savingsVsMostExpensiveUsd",
            "freshness",
            "freshLiveRowCount",
            "notes",
            "receipt",
        ];
        for key in expected {
            assert!(props.contains_key(key), "QuoteResponse missing property {key}");
            assert!(required.contains(&key), "QuoteResponse missing required {key}");
        }
        assert_eq!(props.len(), expected.len(), "QuoteResponse must match real fields exactly");

        // Field-for-field against the real comparison serializer plus inserted receipt.
        let fixture = fixture_comparison();
        let mut actual: Vec<&str> = fixture
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        actual.push("receipt");
        actual.sort_unstable();
        let mut schema_keys: Vec<&str> = props.keys().map(String::as_str).collect();
        schema_keys.sort_unstable();
        assert_eq!(actual, schema_keys);

        assert_eq!(
            schema["properties"]["quotes"]["items"]["$ref"],
            "#/components/schemas/Quote"
        );
        assert_eq!(
            schema["properties"]["rejectedQuotes"]["items"]["$ref"],
            "#/components/schemas/Quote"
        );
        assert_eq!(
            schema["properties"]["receipt"]["$ref"],
            "#/components/schemas/Receipt"
        );
        assert!(spec["components"]["schemas"]["Quote"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "comparable"));
    }

    #[tokio::test]
    async fn contact_and_quote_output_schema_surfaces_consistent() {
        let srv = spawn_test_server().await;
        let client = test_client();

        let openapi: Value = client
            .get(format!("{}/openapi.json", srv.base))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(openapi["info"]["contact"]["email"], CONTACT_EMAIL);
        assert_eq!(openapi["info"]["contact"]["url"], CONTACT_URL);
        assert_eq!(
            openapi["paths"]["/api/quote"]["get"]["responses"]["200"]["content"]
                ["application/json"]["schema"]["$ref"],
            "#/components/schemas/QuoteResponse"
        );

        let llms = client
            .get(format!("{}/llms.txt", srv.base))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(llms.contains(CONTACT_EMAIL));
        assert!(llms.contains("QuoteResponse"));
        assert!(llms.contains("eip155:143 primary"));
        assert!(llms.contains("eip155:8453 second"));

        let wk: Value = client
            .get(format!("{}/.well-known/x402", srv.base))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(wk["contact"]["email"], CONTACT_EMAIL);
        assert_eq!(wk["contactEmail"], CONTACT_EMAIL);
        assert_eq!(wk["accepts"].as_array().unwrap().len(), 2);
        assert_eq!(wk["resources"][0]["method"], "GET");
        assert_eq!(wk["resources"][1]["method"], "GET");
        assert_eq!(wk["accepts"][0]["amount"], "20000");
        assert_eq!(wk["accepts"][1]["amount"], "20000");

        let docs = client
            .get(format!("{}/docs", srv.base))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(docs.contains(CONTACT_EMAIL));
        assert!(docs.contains(CONTACT_URL));
        assert!(docs.contains("eip155:8453"));

        // Unpaid challenge stays unchanged: two accepts, Monad first, Base second.
        let unpaid = client
            .get(format!("{}/api/quote?gpu=H100&variant=SXM&hours=168", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(unpaid.status(), 402);
        let challenge: Value = unpaid.json().await.unwrap();
        assert_eq!(challenge["accepts"].as_array().unwrap().len(), 2);
        assert_eq!(challenge["accepts"][0]["network"], "eip155:143");
        assert_eq!(challenge["accepts"][1]["network"], "eip155:8453");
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
            ui::docs_page(&inference::accuracy_report_with_keys(None, None), "20000", None);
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

        for path in ["/console", "/partials/preview"] {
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
        assert!(quote_schema["properties"]["freshness"].is_object());
        let freshness_schema = &spec["components"]["schemas"]["Freshness"];
        assert_eq!(freshness_schema["properties"]["status"]["enum"], json!(["fresh", "stale", "curated"]));
        assert_eq!(freshness_schema["properties"]["sourceType"]["enum"], json!(["live-api", "curated"]));
        assert!(spec["paths"]["/api/quote"]["get"]["responses"]["503"].is_object());
        let quote_desc = spec["paths"]["/api/quote"]["get"]["description"].as_str().unwrap();
        assert!(quote_desc.contains("no_fresh_live_rows"));
        assert!(quote_desc.contains("settlement was never called"));
        let preview_desc = spec["paths"]["/api/preview"]["get"]["description"].as_str().unwrap();
        assert!(preview_desc.contains("freshness"));
        assert!(preview_desc.contains("60 minutes"));
        let kinds = quote_schema["properties"]["sourcePassageKind"]["enum"]
            .as_array()
            .unwrap();
        assert!(!kinds.iter().any(|k| k == "redacted"));
        assert!(spec["components"]["schemas"]["Preview"]["properties"]["quotes"]
            .is_object());
        let docs_html =
            ui::docs_page(&inference::accuracy_report_with_keys(None, None), "20000", None);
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
            "/console",
            "/dashboard",
            "/login",
            "/signup",
            "/logout",
            "/fixing",
            "/api/fixing",
            "/api/fixing/history",
            "/api/live/feed",
            "/partials/preview",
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

    struct TestServer {
        base: String,
        state: Arc<AppState>,
        dir: std::path::PathBuf,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn spawn_test_server() -> TestServer {
        spawn_test_server_with_cfg(X402Config::from_env()).await
    }

    async fn spawn_test_server_with_cfg(cfg: X402Config) -> TestServer {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rackcite-http-test-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let state = Arc::new(AppState {
            cfg,
            http_client: reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            store: ReceiptStore::new(dir.join("receipts.json")),
            gateway_cfg: Arc::new(gateway::GatewayConfig::from_env()),
            snapshot_store: gateway::SnapshotStore::new(dir.join("snapshot.json")),
            accounts: accounts::AccountStore::new(dir.join("accounts.json")).unwrap(),
            fixings: fixing::FixingStore::new(dir.join("fixing.json")),
            quote_cache: live::QuoteCache::default(),
            activity: live::ActivityLog::default(),
            login_limiter: accounts::RateLimiter::default(),
            signup_limiter: accounts::RateLimiter::default(),
            waitlist: waitlist::WaitlistStore::new(dir.join("waitlist.jsonl")),
            verdict_accuracy: verdict_accuracy::VerdictAccuracyStore::new(
                dir.join("verdict-accuracy.json"),
            ),
        });
        let app = build_app(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        TestServer {
            base: format!("http://{addr}"),
            state,
            dir,
        }
    }

    fn test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    fn url_encode_form(value: &str) -> String {
        let mut out = String::new();
        for b in value.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    fn set_cookie_value(resp: &reqwest::Response, name: &str) -> Option<String> {
        for raw in resp.headers().get_all("set-cookie").iter() {
            let line = raw.to_str().ok()?;
            let first = line.split(';').next()?.trim();
            if let Some((k, v)) = first.split_once('=') {
                if k.trim() == name {
                    return Some(v.trim().to_string());
                }
            }
        }
        None
    }

    fn extract_hidden_csrf(html: &str) -> String {
        let needle = "name=\"_csrf\" value=\"";
        let idx = html.find(needle).expect("csrf hidden input present") + needle.len();
        let rest = &html[idx..];
        let end = rest.find('"').expect("csrf value closed");
        rest[..end].to_string()
    }

    fn extract_session_key(html: &str) -> String {
        let idx = html.find("rc_live_").expect("full api key shown once");
        let rest = &html[idx..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        rest[..end].to_string()
    }

    async fn signup_and_session(
        client: &reqwest::Client,
        base: &str,
        email: &str,
        password: &str,
    ) -> (String, String) {
        let resp = client.get(format!("{base}/signup")).send().await.unwrap();
        assert_eq!(resp.status(), 200);
        let csrf = set_cookie_value(&resp, accounts::CSRF_COOKIE).expect("anon csrf cookie");
        let body = resp.text().await.unwrap();
        assert_eq!(extract_hidden_csrf(&body), csrf);
        let form = format!(
            "_csrf={csrf}&email={}&password={}&next=%2Fdashboard",
            url_encode_form(email),
            url_encode_form(password)
        );
        let post = client
            .post(format!("{base}/signup"))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body(form)
            .send()
            .await
            .unwrap();
        assert_eq!(post.status(), 303);
        let session = set_cookie_value(&post, accounts::SESSION_COOKIE).expect("session cookie");
        (csrf, session)
    }

    async fn dashboard_csrf(
        client: &reqwest::Client,
        base: &str,
        session: &str,
    ) -> String {
        let resp = client
            .get(format!("{base}/dashboard"))
            .header("cookie", format!("{}={session}", accounts::SESSION_COOKIE))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body = resp.text().await.unwrap();
        extract_hidden_csrf(&body)
    }

    #[tokio::test]
    async fn viewer_html_responses_are_no_store_and_vary_on_cookie() {
        let srv = spawn_test_server().await;
        let client = test_client();
        let user = srv
            .state
            .accounts
            .signup("cache-viewer@example.org", "correct-horse-battery-9")
            .await
            .unwrap();
        let (token, _csrf) = srv.state.accounts.create_session(&user.id).await.unwrap();
        let cookie = format!("{}={token}", accounts::SESSION_COOKIE);

        for path in ["/", "/docs", "/pricing", "/accuracy", "/fixing", "/perks"] {
            for use_cookie in [false, true] {
                let mut req = client.get(format!("{}{path}", srv.base));
                if use_cookie {
                    req = req.header("cookie", &cookie);
                }
                let resp = req.send().await.unwrap();
                assert_eq!(resp.status(), 200, "path={path} cookie={use_cookie}");
                assert_eq!(
                    resp.headers().get("cache-control").and_then(|v| v.to_str().ok()),
                    Some("no-store"),
                    "path={path} cookie={use_cookie}"
                );
                let vary = resp
                    .headers()
                    .get("vary")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                assert!(vary.contains("cookie"), "path={path} vary={vary}");
                assert!(vary.contains("accept"), "path={path} vary={vary}");
            }
        }

        // /receipts HTML embeds the viewer and must not be cached; JSON varies on
        // Accept and Cookie as well so shared caches cannot cross-serve.
        for accept in ["text/html", "application/json"] {
            let resp = client
                .get(format!("{}/receipts", srv.base))
                .header("accept", accept)
                .header("cookie", &cookie)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200, "accept={accept}");
            let vary = resp
                .headers()
                .get("vary")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            assert!(vary.contains("cookie") && vary.contains("accept"), "accept={accept} vary={vary}");
            if accept == "text/html" {
                assert_eq!(
                    resp.headers().get("cache-control").and_then(|v| v.to_str().ok()),
                    Some("no-store")
                );
            }
        }
    }

    #[tokio::test]
    async fn dashboard_reports_unavailable_receipt_store_instead_of_empty_history() {
        let srv = spawn_test_server().await;
        let client = test_client();
        let user = srv
            .state
            .accounts
            .signup("receipts-error@example.org", "correct-horse-battery-9")
            .await
            .unwrap();
        let (token, _csrf) = srv.state.accounts.create_session(&user.id).await.unwrap();
        std::fs::write(srv.state.store.path(), "{not valid json").unwrap();
        let resp = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", format!("{}={token}", accounts::SESSION_COOKIE))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let html = resp.text().await.unwrap();
        assert!(
            html.contains("Receipt history temporarily unavailable"),
            "dashboard must surface receipt store read errors"
        );
        assert!(!html.contains("No mainnet receipts yet for this account"));
    }

    #[tokio::test]
    async fn http_auth_csrf_session_rate_limit_and_logout_flow() {
        let srv = spawn_test_server().await;
        let client = test_client();

        // Unauthenticated dashboard redirects to login with safe next.
        let unauth = client.get(format!("{}/dashboard", srv.base)).send().await.unwrap();
        assert_eq!(unauth.status(), 303);
        assert_eq!(
            unauth.headers().get("location").unwrap().to_str().unwrap(),
            "/login?next=%2Fdashboard"
        );

        // Signup GET sets anon CSRF cookie; form token matches.
        let get = client.get(format!("{}/signup", srv.base)).send().await.unwrap();
        assert_eq!(get.status(), 200);
        let csrf = set_cookie_value(&get, accounts::CSRF_COOKIE).expect("csrf cookie");
        let signup_html = get.text().await.unwrap();
        assert_eq!(extract_hidden_csrf(&signup_html), csrf);
        assert!(signup_html.contains("Console"));
        assert!(!signup_html.contains("href=\"/perks\""));

        // Missing / bad CSRF -> 403.
        let no_csrf = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body("email=a%40example.com&password=correct-horse-battery")
            .send()
            .await
            .unwrap();
        assert_eq!(no_csrf.status(), 403);
        let bad_csrf = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body("_csrf=deadbeef&email=a%40example.com&password=correct-horse-battery")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_csrf.status(), 403);

        // Validation: bad email / short password -> 400.
        let bad_email = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body(format!("_csrf={csrf}&email=not-an-email&password=correct-horse-battery"))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_email.status(), 400);
        let short_pw = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body(format!("_csrf={csrf}&email=short%40example.com&password=short"))
            .send()
            .await
            .unwrap();
        assert_eq!(short_pw.status(), 400);

        // Valid signup -> 303 /dashboard with HttpOnly SameSite=Lax cookie.
        let form = format!(
            "_csrf={csrf}&email={}&password={}&next=%2Fdashboard",
            url_encode_form("User@Example.com"),
            url_encode_form("correct-horse-battery-9")
        );
        let post = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body(form)
            .send()
            .await
            .unwrap();
        assert_eq!(post.status(), 303);
        assert_eq!(
            post.headers().get("location").unwrap().to_str().unwrap(),
            "/dashboard"
        );
        let session_cookie_header = post
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .find(|v| v.starts_with("rackcite_session="))
            .unwrap();
        assert!(session_cookie_header.contains("HttpOnly"));
        assert!(session_cookie_header.contains("SameSite=Lax"));
        assert!(session_cookie_header.contains("Path=/"));
        assert!(session_cookie_header.contains("Max-Age=604800"));
        assert!(!session_cookie_header.contains("Secure"));
        let session = set_cookie_value(&post, accounts::SESSION_COOKIE).unwrap();

        // Duplicate signup -> generic 409.
        let dup = client
            .post(format!("{}/signup", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
            .body(format!(
                "_csrf={csrf}&email=user%40example.com&password=correct-horse-battery-9"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(dup.status(), 409);
        let dup_body = dup.text().await.unwrap();
        assert!(dup_body.contains("could not create a new account"));

        // Authenticated dashboard shows email, no password hash, and session CSRF token.
        let dash = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", format!("{}={session}", accounts::SESSION_COOKIE))
            .send()
            .await
            .unwrap();
        assert_eq!(dash.status(), 200);
        let dash_html = dash.text().await.unwrap();
        assert!(dash_html.contains("user@example.com"));
        assert!(!dash_html.contains("$argon2"));
        assert!(dash_html.contains("No mainnet receipts yet for this account"));
        assert!(!dash_html.contains("href=\"/perks\""));
        let session_csrf = extract_hidden_csrf(&dash_html);

        // Logout without CSRF -> 403; with CSRF -> 303 and session invalidated.
        let logout_bad = client
            .post(format!("{}/logout", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={session}", accounts::SESSION_COOKIE))
            .body("")
            .send()
            .await
            .unwrap();
        assert_eq!(logout_bad.status(), 403);
        let logout_ok = client
            .post(format!("{}/logout", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", format!("{}={session}", accounts::SESSION_COOKIE))
            .body(format!("_csrf={session_csrf}"))
            .send()
            .await
            .unwrap();
        assert_eq!(logout_ok.status(), 303);
        assert_eq!(
            logout_ok.headers().get("location").unwrap().to_str().unwrap(),
            "/"
        );
        let after_logout = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", format!("{}={session}", accounts::SESSION_COOKIE))
            .send()
            .await
            .unwrap();
        assert_eq!(after_logout.status(), 303);

        // Login: wrong password and unknown email share the same generic message.
        let login_get = client.get(format!("{}/login?next=https%3A%2F%2Fevil.test", srv.base)).send().await.unwrap();
        assert_eq!(login_get.status(), 200);
        let login_csrf = set_cookie_value(&login_get, accounts::CSRF_COOKIE).unwrap();
        let login_html = login_get.text().await.unwrap();
        assert!(login_html.contains("value=\"/dashboard\""), "unsafe next must be sanitized");
        let login_attempt = |email: &str, password: &str| {
            let client = client.clone();
            let base = srv.base.clone();
            let csrf = login_csrf.clone();
            let body = format!(
                "_csrf={csrf}&email={}&password={}&next=%2Fdashboard",
                url_encode_form(email),
                url_encode_form(password)
            );
            async move {
                client
                    .post(format!("{base}/login"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("{}={csrf}", accounts::CSRF_COOKIE))
                    .body(body)
                    .send()
                    .await
                    .unwrap()
            }
        };
        let wrong = login_attempt("user@example.com", "wrong-password-123").await;
        assert_eq!(wrong.status(), 401);
        let wrong_body = wrong.text().await.unwrap();
        assert!(wrong_body.contains("Invalid email or password."));
        let unknown = login_attempt("nobody@example.com", "wrong-password-123").await;
        assert_eq!(unknown.status(), 401);
        let unknown_body = unknown.text().await.unwrap();
        assert!(unknown_body.contains("Invalid email or password."));
        assert!(!unknown_body.contains("no such user"));
        assert!(!unknown_body.contains("not found"));

        // Rate limit: 10 failed logins per email+IP / 15 min -> 429 generic.
        for _ in 0..10 {
            let r = login_attempt("ratelimit@example.com", "wrong-password-123").await;
            assert_eq!(r.status(), 401);
        }
        let limited = login_attempt("ratelimit@example.com", "wrong-password-123").await;
        assert_eq!(limited.status(), 429);
        assert_eq!(limited.headers().get("retry-after").unwrap().to_str().unwrap(), "60");
        let limited_body = limited.text().await.unwrap();
        assert!(limited_body.contains("Too many login attempts"));

        // Correct login -> 303 /dashboard with a fresh session cookie.
        let ok = login_attempt("user@example.com", "correct-horse-battery-9").await;
        assert_eq!(ok.status(), 303);
        let ok_cookie = set_cookie_value(&ok, accounts::SESSION_COOKIE).expect("login session");
        let dash2 = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", format!("{}={ok_cookie}", accounts::SESSION_COOKIE))
            .send()
            .await
            .unwrap();
        assert_eq!(dash2.status(), 200);
    }

    #[tokio::test]
    async fn http_api_key_watchlist_live_fixing_and_public_console_flow() {
        let srv = spawn_test_server().await;
        let client = test_client();
        let email = "apikey@example.com";
        let (_anon_csrf, session) =
            signup_and_session(&client, &srv.base, email, "correct-horse-battery-9").await;
        let csrf = dashboard_csrf(&client, &srv.base, &session).await;
        let session_cookie = format!("{}={session}", accounts::SESSION_COOKIE);
        let user = srv.state.accounts.find_user_by_email(email).await.unwrap();

        // API key create: full key shown once, only prefix stored/listed afterwards.
        let created = client
            .post(format!("{}/dashboard/api-keys", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", session_cookie.clone())
            .body(format!("_csrf={csrf}&name={}", url_encode_form("CI <key>")))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), 200);
        let created_html = created.text().await.unwrap();
        assert!(created_html.contains("shown ONCE"));
        assert!(created_html.contains("CI &lt;key&gt;"));
        let raw_key = extract_session_key(&created_html);
        assert!(raw_key.starts_with("rc_live_"));
        assert!(raw_key.len() > 24);
        let dash_html = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", session_cookie.clone())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(!dash_html.contains(&raw_key), "full key must only appear once");
        assert!(dash_html.contains(&raw_key[..16]));

        // Invalid presented API key -> 401 generic (only when header is presented).
        let bad_key = client
            .get(format!("{}/api/preview?gpu=H100&variant=SXM&hours=168", srv.base))
            .header("x-api-key", "rc_live_bogus")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_key.status(), 401);
        let bad_body: Value = bad_key.json().await.unwrap();
        assert_eq!(bad_body["error"], "invalid_api_key");

        // Valid API key ties unpaid quote challenge usage; x402 payment is never bypassed.
        let challenge = client
            .get(format!("{}/api/quote?gpu=H100&variant=SXM&hours=168&billing=on-demand", srv.base))
            .header("x-api-key", &raw_key)
            .send()
            .await
            .unwrap();
        assert_eq!(challenge.status(), 402);
        assert!(challenge.headers().get("payment-required").is_some());
        let challenge_body: Value = challenge.json().await.unwrap();
        assert_eq!(challenge_body["x402Version"], 2);
        assert_eq!(challenge_body["accepts"][0]["network"], "eip155:143");
        assert_eq!(challenge_body["accepts"][0]["amount"], "20000");
        assert_eq!(srv.state.accounts.usage_for(&user.id).await.quote_challenge_count, 1);
        let history = srv.state.accounts.quote_history_for(&user.id).await;
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].kind, "quote-challenge");

        // Bearer API key also accepted on /api/quote (still 402 unpaid).
        let bearer = client
            .get(format!("{}/api/quote?gpu=H100", srv.base))
            .header("authorization", format!("Bearer {raw_key}"))
            .send()
            .await
            .unwrap();
        assert_eq!(bearer.status(), 402);
        assert_eq!(srv.state.accounts.usage_for(&user.id).await.quote_challenge_count, 2);

        // Lowercase/mixed-case Bearer scheme is accepted (HTTP auth schemes are case-insensitive).
        for scheme in ["bearer", "BEARER"] {
            let mixed = client
                .get(format!("{}/api/quote?gpu=H100", srv.base))
                .header("authorization", format!("{scheme} {raw_key}"))
                .send()
                .await
                .unwrap();
            assert_eq!(mixed.status(), 402, "scheme {scheme}");
        }
        assert_eq!(srv.state.accounts.usage_for(&user.id).await.quote_challenge_count, 4);

        // Revoke requires confirm=yes, then the key is rejected with 401.
        let keys = srv.state.accounts.list_api_keys(&user.id).await;
        let key_id = keys[0].id.clone();
        let revoke_no_confirm = client
            .post(format!("{}/dashboard/api-keys/revoke", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", session_cookie.clone())
            .body(format!("_csrf={csrf}&key_id={key_id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(revoke_no_confirm.status(), 400);
        let revoke_ok = client
            .post(format!("{}/dashboard/api-keys/revoke", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", session_cookie.clone())
            .body(format!("_csrf={csrf}&key_id={key_id}&confirm=yes"))
            .send()
            .await
            .unwrap();
        assert_eq!(revoke_ok.status(), 303);
        let revoked = client
            .get(format!("{}/api/quote?gpu=H100", srv.base))
            .header("x-api-key", &raw_key)
            .send()
            .await
            .unwrap();
        assert_eq!(revoked.status(), 401);

        // Watchlist CRUD validation and HTML escaping.
        let add = |gpu: &str, variant: &str, target: &str| {
            let client = client.clone();
            let base = srv.base.clone();
            let cookie = session_cookie.clone();
            let csrf = csrf.clone();
            let body = format!(
                "_csrf={csrf}&gpu={}&variant={}&target_price={}",
                url_encode_form(gpu),
                url_encode_form(variant),
                url_encode_form(target)
            );
            async move {
                client
                    .post(format!("{base}/dashboard/watchlist"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", cookie)
                    .body(body)
                    .send()
                    .await
                    .unwrap()
            }
        };
        assert_eq!(add("H100", "SXM", "2.50").await.status(), 303);
        assert_eq!(add("H100", "SXM", "2.00").await.status(), 400);
        assert_eq!(add("H100", "BADVAR", "2.00").await.status(), 400);
        assert_eq!(add("H100", "SXM", "-1").await.status(), 400);
        assert_eq!(add("NOPE", "SXM", "2.00").await.status(), 400);
        let wl = srv.state.accounts.watchlist_for(&user.id).await;
        assert_eq!(wl.len(), 1);
        let item_id = wl[0].id.clone();
        let dash_wl = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", session_cookie.clone())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(dash_wl.contains("H100"));
        assert!(dash_wl.contains("SXM"));
        assert!(dash_wl.contains("$2.50"));
        let remove = client
            .post(format!("{}/dashboard/watchlist/remove", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", session_cookie.clone())
            .body(format!("_csrf={csrf}&item_id={item_id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(remove.status(), 303);
        assert!(srv.state.accounts.watchlist_for(&user.id).await.is_empty());

        // Public console works without login and keeps locked fields locked.
        let console = client.get(format!("{}/console", srv.base)).send().await.unwrap();
        assert_eq!(console.status(), 200);
        let console_html = console.text().await.unwrap();
        assert!(console_html.contains("Public preview console"));
        assert!(console_html.contains("no login needed"));
        assert!(console_html.contains("What stays locked"));
        assert!(!console_html.contains("href=\"/perks\""));

        let preview = client
            .get(format!("{}/api/preview?gpu=H100&variant=SXM&hours=168", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(preview.status(), 200);
        let preview_json: Value = preview.json().await.unwrap();
        assert_eq!(preview_json["limited"], true);
        assert_eq!(preview_json["redacted"], false);
        assert!(preview_json["quotes"].as_array().unwrap().len() <= 1);
        assert_no_locked_keys(&preview_json);
        assert_eq!(preview_json["locked"], json!(PREVIEW_LOCKED));

        // Record a real fixing from the cached comparison, then verify live feed/fixing APIs.
        let rows = live::compute_fixing_rows(&srv.state.quote_cache).await;
        assert!(!rows.is_empty(), "real curated/live rows should produce a fixing");
        let recorded = srv
            .state
            .fixings
            .record_if_due(rows, accounts::now_unix(), 3600)
            .await
            .unwrap();
        assert!(recorded.is_some());
        let feed = client
            .get(format!("{}/api/live/feed", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(feed.status(), 200);
        let feed_json: Value = feed.json().await.unwrap();
        assert!(feed_json["generatedAt"].as_str().is_some());
        let ticker = feed_json["ticker"].as_array().unwrap();
        assert!(!ticker.is_empty());
        for row in ticker {
            assert!(row["gpu"].as_str().is_some());
            assert!(row["variant"].as_str().is_some());
            assert!(row["provider"].as_str().is_some());
            assert!(row["pricePerHourUsd"].as_f64().unwrap() > 0.0);
            assert!(row.get("deltaVsPrevFixingPct").is_some());
        }
        assert_eq!(feed_json["counters"]["catalogModels"], 39);
        assert_eq!(feed_json["counters"]["catalogVariants"], 50);
        assert!(feed_json["activity"].is_array());
        assert_eq!(feed_json["fixing"]["chainValid"], true);
        assert!(!feed_json["fixingSparkline"]["points"].as_array().unwrap().is_empty());
        // Public activity never contains PII.
        let activity_str = feed_json["activity"].to_string();
        assert!(!activity_str.contains(email));
        assert!(!activity_str.contains("127.0.0.1"));
        // Each persisted fixing appears exactly once (no duplicate session event).
        let fixing_events = feed_json["activity"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "fixing")
            .count();
        assert_eq!(fixing_events, 1, "fixing activity must be published once");

        let fixing = client.get(format!("{}/api/fixing", srv.base)).send().await.unwrap();
        assert_eq!(fixing.status(), 200);
        let fixing_json: Value = fixing.json().await.unwrap();
        assert_eq!(fixing_json["chainValid"], true);
        assert!(fixing_json["latest"].is_object());
        assert!(fixing_json["historyBeginsAt"].as_str().is_some());
        let history = client
            .get(format!("{}/api/fixing/history?limit=1", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(history.status(), 200);
        let history_json: Value = history.json().await.unwrap();
        assert_eq!(history_json["fixings"].as_array().unwrap().len(), 1);
        assert_eq!(history_json["chainValid"], true);
        let fixing_page = client.get(format!("{}/fixing", srv.base)).send().await.unwrap();
        assert_eq!(fixing_page.status(), 200);
        let fixing_html = fixing_page.text().await.unwrap();
        assert!(fixing_html.contains("hash chain verified"));
        assert!(fixing_html.contains("History begins"));

        // MCP tools list/call include fixing and live.
        let list = client
            .post(format!("{}/mcp", srv.base))
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(names.contains(&"rackcite_fixing"));
        assert!(names.contains(&"rackcite_live"));
        let call = client
            .post(format!("{}/mcp", srv.base))
            .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"rackcite_fixing","arguments":{"limit":1}}}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let text = call["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["chainValid"], true);

        // OpenAPI/llms include the new surface and keep unpaid quote terms.
        let openapi = client
            .get(format!("{}/openapi.json", srv.base))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        for path in ["/login", "/signup", "/dashboard", "/console", "/fixing", "/api/live/feed", "/api/fixing", "/api/fixing/history"] {
            assert!(openapi["paths"][path].is_object(), "OpenAPI missing {path}");
        }
        assert!(openapi["components"]["securitySchemes"]["apiKey"].is_object());
        let llms = client
            .get(format!("{}/llms.txt", srv.base))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        for needle in ["/console", "/fixing", "/api/live/feed", "clients/typescript", "clients/python"] {
            assert!(llms.contains(needle), "llms.txt missing {needle}");
        }

        // Fixing read failure is an explicit unavailable state across UI, live feed, and MCP.
        std::fs::write(srv.state.fixings.path(), "{broken").unwrap();
        let bad_page = client.get(format!("{}/fixing", srv.base)).send().await.unwrap();
        assert_eq!(bad_page.status(), 500);
        let bad_html = bad_page.text().await.unwrap();
        assert!(bad_html.contains("Fixing history unavailable"));
        assert!(bad_html.contains("fixing_unavailable"));
        let bad_feed = client
            .get(format!("{}/api/live/feed", srv.base))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(bad_feed["fixingAvailable"], false);
        assert!(bad_feed["fixingError"].as_str().is_some());
        let bad_mcp = client
            .post(format!("{}/mcp", srv.base))
            .json(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rackcite_fixing","arguments":{}}}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(bad_mcp["result"]["isError"], true);
        let bad_text = bad_mcp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(bad_text.contains("fixing_unavailable"));
    }

    #[tokio::test]
    async fn session_rotation_and_logout_fail_closed_on_persist_failure() {
        let srv = spawn_test_server().await;
        let client = test_client();
        let email = "rotate@example.com";
        let password = "correct-horse-battery-9";
        let (_anon, old_session) =
            signup_and_session(&client, &srv.base, email, password).await;
        let csrf = dashboard_csrf(&client, &srv.base, &old_session).await;
        let cookie = format!("{}={old_session}", accounts::SESSION_COOKIE);
        let body = format!(
            "_csrf={csrf}&email={}&password={}&next=%2Fdashboard",
            url_encode_form(email),
            url_encode_form(password)
        );

        // Login rotation creates the replacement first. Let creation succeed and
        // fail old-session deletion: must not report success, must keep old session.
        srv.state.accounts.inject_persist_failure_after(1);
        let failed_rotation = client
            .post(format!("{}/login", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", cookie.clone())
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(failed_rotation.status(), 500);
        assert_eq!(
            failed_rotation.headers().get_all("set-cookie").iter().count(),
            0,
            "failed rotation must not send a new session cookie"
        );
        let failed_html = failed_rotation.text().await.unwrap();
        assert!(failed_html.contains("could not rotate"));
        let still_dash = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", cookie.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(still_dash.status(), 200, "old session stays valid after failed rotation");

        // Logout must fail closed when the session deletion cannot be persisted.
        srv.state.accounts.inject_persist_failure_after(0);
        let failed_logout = client
            .post(format!("{}/logout", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", cookie.clone())
            .body(format!("_csrf={csrf}"))
            .send()
            .await
            .unwrap();
        assert_eq!(failed_logout.status(), 500);
        assert_eq!(
            failed_logout.headers().get_all("set-cookie").iter().count(),
            0,
            "failed logout must not clear the cookie as if revoked"
        );
        let after_failed_logout = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", cookie.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(after_failed_logout.status(), 200);

        // Retry succeeds once persistence recovers.
        let logout_ok = client
            .post(format!("{}/logout", srv.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("cookie", cookie.clone())
            .body(format!("_csrf={csrf}"))
            .send()
            .await
            .unwrap();
        assert_eq!(logout_ok.status(), 303);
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
        let providers = body["providers"]["providers"].as_array().unwrap();
        assert!(providers.iter().any(|p| p["provider"] == "Hyperstack" && p["sourceType"] == "curated"));
        assert!(providers.iter().any(|p| p["provider"] == "Shadeform" && p["sourceType"] == "curated"));
        assert!(providers.iter().any(|p| p["provider"] == "RunPod Secure" && p["sourceType"] == "live-api"));
        assert_eq!(
            body["providers"]["providerCount"].as_u64().unwrap() as usize,
            providers.len()
        );
        let spec = build_openapi();
        for path in ["/api/replay", "/api/accuracy", "/admin/refresh-snapshot", "/api/catalog"] {
            assert!(spec["paths"][path].is_object(), "missing OpenAPI path {path}");
        }
        for field in ["sourcePassage", "snapshotHash", "evidenceId", "requestId"] {
            assert!(spec["components"]["schemas"]["Quote"]["properties"][field].is_object());
        }
    }

    #[tokio::test]
    async fn waitlist_endpoint_validation_duplicate_rate_limit_and_no_listing() {
        let srv = spawn_test_server().await;
        let client = test_client();

        // No public listing endpoint: GET is not allowed and returns no records.
        let get = client
            .get(format!("{}/api/waitlist", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(get.status(), 405);
        let get_text = get.text().await.unwrap();
        assert!(!get_text.contains("@"));
        assert!(!get_text.contains("example.com"));

        // Server-side email validation.
        let bad = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "198.51.100.1")
            .json(&json!({"email": "not-an-email"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), 400);
        let bad_body: Value = bad.json().await.unwrap();
        assert_eq!(bad_body["error"], "invalid_email");

        // Invalid context is rejected.
        let bad_ctx = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "198.51.100.1")
            .json(&json!({"email": "ctx@example.com", "gpu": "H100<script>"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_ctx.status(), 400);
        let bad_ctx_body: Value = bad_ctx.json().await.unwrap();
        assert_eq!(bad_ctx_body["error"], "invalid_context");

        // Non-string context types are rejected rather than silently dropped.
        let bad_type = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "198.51.100.1")
            .json(&json!({"email": "type@example.com", "gpu": ["H100"], "intent": 123}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_type.status(), 400);
        let bad_type_body: Value = bad_type.json().await.unwrap();
        assert_eq!(bad_type_body["error"], "invalid_body");

        // Valid JSON submission appends one record, no email echoed in response.
        let ok = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "198.51.100.2")
            .json(&json!({
                "email": "Waitlist.User+tag@Example.com",
                "intent": "price_alert",
                "gpu": "H100",
                "variant": "SXM"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        let ok_body: Value = ok.json().await.unwrap();
        assert_eq!(ok_body["ok"], true);
        assert_eq!(ok_body["alreadyRegistered"], false);
        assert_eq!(ok_body["alertsLive"], false);
        assert!(!ok_body.to_string().contains("example.com"));
        assert!(!ok_body.to_string().contains("Waitlist.User"));

        // Duplicate email+context is handled without appending again.
        let dup = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "198.51.100.3")
            .json(&json!({
                "email": "waitlist.user+tag@example.com",
                "intent": "price_alert",
                "gpu": "H100",
                "variant": "SXM"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(dup.status(), 200);
        let dup_body: Value = dup.json().await.unwrap();
        assert_eq!(dup_body["ok"], true);
        assert_eq!(dup_body["alreadyRegistered"], true);

        // Storage is append-only JSONL with mode 0600.
        let raw = std::fs::read_to_string(srv.state.waitlist.path()).unwrap();
        assert_eq!(raw.lines().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(srv.state.waitlist.path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "waitlist file must be 0600");
        }

        // Form-encoded submissions are accepted too.
        let form = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "198.51.100.4")
            .header("content-type", "application/x-www-form-urlencoded")
            .body("email=form%40example.com&intent=price_alert&gpu=H200&variant=SXM")
            .send()
            .await
            .unwrap();
        assert_eq!(form.status(), 200);
        let form_body: Value = form.json().await.unwrap();
        assert_eq!(form_body["ok"], true);

        // Per-IP rate limit: 5 requests per window, 6th is 429 with Retry-After.
        for i in 0..5 {
            let r = client
                .post(format!("{}/api/waitlist", srv.base))
                .header("x-forwarded-for", "203.0.113.9")
                .json(&json!({"email": format!("rl{i}@example.com")}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200, "attempt {i}");
        }
        let limited = client
            .post(format!("{}/api/waitlist", srv.base))
            .header("x-forwarded-for", "203.0.113.9")
            .json(&json!({"email": "rl-limited@example.com"}))
            .send()
            .await
            .unwrap();
        assert_eq!(limited.status(), 429);
        assert_eq!(limited.headers().get("retry-after").unwrap().to_str().unwrap(), "60");
        let limited_body: Value = limited.json().await.unwrap();
        assert_eq!(limited_body["error"], "rate_limited");

        // Pricing page is honest: no checkout/subscription, waitlist marked not live.
        let pricing = client
            .get(format!("{}/pricing", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(pricing.status(), 200);
        let pricing_html = pricing.text().await.unwrap();
        assert!(pricing_html.contains("0.02 USDC"));
        assert!(pricing_html.contains("No subscriptions"));
        assert!(pricing_html.contains("Not live yet"));
        assert!(pricing_html.contains("data-waitlist-form"));
        assert!(!pricing_html.contains("href=\"/perks\""));

        // Watchlist surface links to the shared alert waitlist form.
        let (_anon, session) =
            signup_and_session(&client, &srv.base, "waitlist-dash@example.com", "correct-horse-battery-9")
                .await;
        let dash = client
            .get(format!("{}/dashboard", srv.base))
            .header("cookie", format!("{}={session}", accounts::SESSION_COOKIE))
            .send()
            .await
            .unwrap();
        assert_eq!(dash.status(), 200);
        let dash_html = dash.text().await.unwrap();
        assert!(dash_html.contains("data-waitlist-form"));
        assert!(dash_html.contains("action=\"/api/waitlist\""));
        assert!(dash_html.contains("Alerts are not live yet"));

        let spec = build_openapi();
        assert!(spec["paths"]["/pricing"].is_object());
        assert!(spec["paths"]["/api/waitlist"]["post"].is_object());
    }

    #[tokio::test]
    async fn verdict_accuracy_endpoint_empty_state_and_page() {
        let srv = spawn_test_server().await;
        let client = test_client();
        let resp = client
            .get(format!("{}/api/verdict-accuracy", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["kind"], "verdict_accuracy");
        assert_eq!(body["snapshotCount"], 0);
        assert_eq!(body["recheckCount"], 0);
        assert!(body["accuracy"].is_null());
        assert!(body["accuracyPct"].is_null());
        assert_eq!(body["chainValid"], true);
        assert!(body["records"].as_array().unwrap().is_empty());
        assert!(body["distinctFrom"]
            .as_str()
            .unwrap()
            .contains("/api/accuracy"));

        let page = client
            .get(format!("{}/accuracy", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(page.status(), 200);
        let html = page.text().await.unwrap();
        assert!(html.contains("No verdict snapshots recorded yet"));
        assert!(html.contains("starts from zero"));
        assert!(html.contains("/api/accuracy"));

        // Existing inference accuracy surface stays intact.
        let inf = client
            .get(format!("{}/api/accuracy", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(inf.status(), 200);

        let spec = build_openapi();
        assert!(spec["paths"]["/accuracy"].is_object());
        assert!(spec["paths"]["/api/verdict-accuracy"].is_object());
    }

    struct MockFacilitatorState {
        verify_calls: std::sync::atomic::AtomicUsize,
        settle_calls: std::sync::atomic::AtomicUsize,
        verify_code: std::sync::atomic::AtomicU16,
        verify_body: std::sync::Mutex<Value>,
        settle_code: std::sync::atomic::AtomicU16,
        settle_body: std::sync::Mutex<Value>,
        verify_requests: std::sync::Mutex<Vec<Value>>,
        settle_requests: std::sync::Mutex<Vec<Value>>,
        settle_delays_ms: std::sync::Mutex<std::collections::VecDeque<u64>>,
        seen_authorization_headers: std::sync::Mutex<Vec<Option<String>>>,
    }

    async fn mock_verify_handler(
        State(st): State<Arc<MockFacilitatorState>>,
        headers: axum::http::HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        st.verify_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        st.verify_requests.lock().unwrap().push(body);
        st.seen_authorization_headers
            .lock()
            .unwrap()
            .push(headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string));
        let code = st.verify_code.load(std::sync::atomic::Ordering::SeqCst);
        let body = st.verify_body.lock().unwrap().clone();
        (StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), Json(body))
    }

    async fn mock_settle_handler(
        State(st): State<Arc<MockFacilitatorState>>,
        headers: axum::http::HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        st.settle_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        st.settle_requests.lock().unwrap().push(body);
        st.seen_authorization_headers
            .lock()
            .unwrap()
            .push(headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string));
        let delay = st
            .settle_delays_ms
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(0);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let code = st.settle_code.load(std::sync::atomic::Ordering::SeqCst);
        let body = st.settle_body.lock().unwrap().clone();
        (StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), Json(body))
    }

    async fn spawn_mock_facilitator() -> (String, Arc<MockFacilitatorState>) {
        let st = Arc::new(MockFacilitatorState {
            verify_calls: std::sync::atomic::AtomicUsize::new(0),
            settle_calls: std::sync::atomic::AtomicUsize::new(0),
            verify_code: std::sync::atomic::AtomicU16::new(200),
            verify_body: std::sync::Mutex::new(json!({"isValid": true, "payer": "0xmockpayer"})),
            settle_code: std::sync::atomic::AtomicU16::new(200),
            settle_body: std::sync::Mutex::new(json!({"success": true, "transaction": "0xmocktx"})),
            verify_requests: std::sync::Mutex::new(Vec::new()),
            settle_requests: std::sync::Mutex::new(Vec::new()),
            settle_delays_ms: std::sync::Mutex::new(std::collections::VecDeque::new()),
            seen_authorization_headers: std::sync::Mutex::new(Vec::new()),
        });
        let app = Router::new()
            .route("/verify", post(mock_verify_handler))
            .route("/settle", post(mock_settle_handler))
            .with_state(st.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), st)
    }

    static SNAPSHOT_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());


    fn payment_payload_for(network: &str, nonce: &str) -> Value {
        let (asset, name) = if network == BASE_NETWORK {
            (BASE_USDC_ASSET, "USD Coin")
        } else {
            (USDC_ASSET, "USDC")
        };
        json!({
            "x402Version": 2,
            "accepted": {
                "scheme": "exact",
                "network": network,
                "amount": "20000",
                "asset": asset,
                "payTo": x402::DEFAULT_PAY_TO,
                "maxTimeoutSeconds": 300,
                "extra": {"name": name, "version": "2"}
            },
            "payload": {
                "signature": format!("0xsig-{network}-{nonce}"),
                "authorization": {
                    "from": "0x1111111111111111111111111111111111111111",
                    "to": x402::DEFAULT_PAY_TO,
                    "value": "20000",
                    "validAfter": "0",
                    "validBefore": "9999999999",
                    "nonce": nonce
                }
            }
        })
    }

    fn write_fresh_gh200_snapshot(path: &std::path::Path) {
        let now = rfc3339_now();
        let snapshot = json!({
            "updatedAt": now,
            "rows": [{
                "provider": "Lambda",
                "gpu": "GH200",
                "variant": "standard",
                "billing": "on-demand",
                "pricePerHourUsd": 2.19,
                "sourceUrl": "https://lambda.com/pricing",
                "checkedAt": now,
                "sourceType": "gateway-evidence",
                "sourcePassage": "NVIDIA GH200 96 GB ... PRICE/GPU/HR $2.19 (1x GPU instance)",
                "sourcePassageKind": "curated-snapshot"
            }],
            "attempts": []
        });
        std::fs::write(path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    }

    #[tokio::test]
    async fn two_rail_quote_routing_receipts_replay_and_fail_closed() {
        let _env_guard = SNAPSHOT_ENV_LOCK.lock().await;
        let (monad_url, monad_mock) = spawn_mock_facilitator().await;
        let (base_url, base_mock) = spawn_mock_facilitator().await;
        base_mock.settle_body.lock().unwrap().clone_from(&json!({"success": true, "transaction": "0xbase_tx_1"}));
        monad_mock.settle_body.lock().unwrap().clone_from(&json!({"success": true, "transaction": "0xmonad_tx_1"}));
        let cfg = X402Config {
            pay_to: x402::DEFAULT_PAY_TO.to_string(),
            facilitator_url: monad_url,
            facilitator_url_base: base_url,
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: 5,
        };
        let snap_path = std::env::temp_dir().join(format!(
            "rackcite-a3-snapshot-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_fresh_gh200_snapshot(&snap_path);
        std::env::set_var("SNAPSHOT_FILE", &snap_path);
        let srv = spawn_test_server_with_cfg(cfg).await;
        let client = test_client();

        // Unpaid challenge offers exactly two accepts: Monad first, Base second.
        let unpaid = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168&billing=on-demand", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(unpaid.status(), 402);
        let challenge: Value = unpaid.json().await.unwrap();
        let accepts = challenge["accepts"].as_array().unwrap();
        assert_eq!(accepts.len(), 2);
        assert_eq!(accepts[0]["network"], "eip155:143");
        assert_eq!(accepts[1]["network"], "eip155:8453");
        assert_eq!(accepts[0]["payTo"], accepts[1]["payTo"]);
        assert_eq!(accepts[1]["asset"], BASE_USDC_ASSET);
        assert_eq!(accepts[1]["extra"]["name"], "USD Coin");

        // Discovery and MCP quote_challenge advertise both rails, Monad first.
        let wk: Value = client
            .get(format!("{}/.well-known/x402", srv.base))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(wk["resources"].as_array().unwrap().len(), 2);
        assert_eq!(wk["resources"][0]["network"], "eip155:143");
        assert_eq!(wk["resources"][1]["network"], "eip155:8453");
        assert_eq!(wk["accepts"].as_array().unwrap().len(), 2);
        let mcp = client
            .post(format!("{}/mcp", srv.base))
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"quote_challenge","arguments":{}}}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let mcp_text = mcp["result"]["content"][0]["text"].as_str().unwrap();
        let mcp_json: Value = serde_json::from_str(mcp_text).unwrap();
        assert_eq!(mcp_json["accepts"].as_array().unwrap().len(), 2);
        assert_eq!(mcp_json["accepts"][0]["network"], "eip155:143");
        assert_eq!(mcp_json["accepts"][1]["network"], "eip155:8453");

        // Base rail: verify+settle routed to the Base facilitator; receipt records network.
        let base_payload = payment_payload_for(BASE_NETWORK, "0xbase1");
        let base_header = encode_base64_json(&base_payload);
        let paid_base = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168&billing=on-demand", srv.base))
            .header("payment-signature", &base_header)
            .send()
            .await
            .unwrap();
        assert_eq!(paid_base.status(), 200);
        let base_body: Value = paid_base.json().await.unwrap();
        assert_eq!(base_body["receipt"]["network"], "eip155:8453");
        assert_eq!(base_body["receipt"]["txHash"], "0xbase_tx_1");
        assert_eq!(base_body["receipt"]["asset"], BASE_USDC_ASSET);
        assert!(base_body["receipt"]["idempotencyKey"]
            .as_str()
            .unwrap()
            .starts_with("eip155:8453:"));
        assert_eq!(base_body["quotes"][0]["freshness"]["status"], "fresh");
        assert_eq!(base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(monad_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(monad_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

        // Replay of the same payload on the same network is rejected before settle.
        let replay = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168&billing=on-demand", srv.base))
            .header("payment-signature", &base_header)
            .send()
            .await
            .unwrap();
        assert_eq!(replay.status(), 409);
        let replay_body: Value = replay.json().await.unwrap();
        assert_eq!(replay_body["error"], "payment_replay_detected");
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Same nonce/signature on Monad is a different network-scoped key and
        // routes to the Monad facilitator; receipt records eip155:143.
        let monad_payload = payment_payload_for(NETWORK, "0xbase1");
        let monad_header = encode_base64_json(&monad_payload);
        let paid_monad = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168&billing=on-demand", srv.base))
            .header("payment-signature", &monad_header)
            .send()
            .await
            .unwrap();
        assert_eq!(paid_monad.status(), 200);
        let monad_body: Value = paid_monad.json().await.unwrap();
        assert_eq!(monad_body["receipt"]["network"], "eip155:143");
        assert_eq!(monad_body["receipt"]["txHash"], "0xmonad_tx_1");
        assert_eq!(monad_body["receipt"]["asset"], USDC_ASSET);
        assert_eq!(monad_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(monad_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Unsupported network and requirement mismatch fail closed with no calls.
        let bad_net = payment_payload_for("eip155:1", "0xbadnet");
        let r = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base))
            .header("payment-signature", encode_base64_json(&bad_net))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400);
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "unsupported_network");

        let mut mismatch = payment_payload_for(BASE_NETWORK, "0xmismatch");
        mismatch["accepted"]["asset"] = json!(USDC_ASSET);
        let r = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base))
            .header("payment-signature", encode_base64_json(&mismatch))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400);
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "payment_requirements_mismatch");
        assert_eq!(base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Facilitator verify rejection fails closed (402, no settle, no quote data).
        *base_mock.verify_body.lock().unwrap() = json!({"isValid": false, "invalidReason": "bad sig"});
        let denied_payload = payment_payload_for(BASE_NETWORK, "0xdenied");
        let r = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base))
            .header("payment-signature", encode_base64_json(&denied_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Facilitator clean settle failure fails closed with no paid/attempt
        // receipt left behind, and the same payload can be retried later.
        *base_mock.verify_body.lock().unwrap() = json!({"isValid": true, "payer": "0xmockpayer"});
        *base_mock.settle_body.lock().unwrap() = json!({"success": false, "errorReason": "insufficient funds"});
        let settle_fail_payload = payment_payload_for(BASE_NETWORK, "0xsettlefail");
        let r = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base))
            .header("payment-signature", encode_base64_json(&settle_fail_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let receipts = srv.state.store.list().await.unwrap();
        assert!(
            !receipts.iter().any(|x| x.idempotency_key.as_deref()
                == Some(x402::payment_idempotency_key(BASE_NETWORK, &settle_fail_payload).as_str())),
            "clean settle failure must not leave a replay-blocking receipt"
        );
        assert!(receipts.iter().all(|x| x.network != "eip155:8453" || x.status != "settlement_attempted"));
        // Retry the same payload after the facilitator can settle: allowed, one settled receipt.
        *base_mock.settle_body.lock().unwrap() = json!({"success": true, "transaction": "0xbase_retry_ok"});
        let retry = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base))
            .header("payment-signature", encode_base64_json(&settle_fail_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(retry.status(), 200);
        let retry_body: Value = retry.json().await.unwrap();
        assert_eq!(retry_body["receipt"]["txHash"], "0xbase_retry_ok");
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 3);
        *base_mock.settle_body.lock().unwrap() = json!({"success": false, "errorReason": "insufficient funds"});

        // Facilitator HTTP error fails closed.
        base_mock.verify_code.store(500, std::sync::atomic::Ordering::SeqCst);
        let err_payload = payment_payload_for(BASE_NETWORK, "0xverr");
        let r = client
            .get(format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base))
            .header("payment-signature", encode_base64_json(&err_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        std::env::remove_var("SNAPSHOT_FILE");
        let _ = std::fs::remove_file(&snap_path);
    }

    struct PaidEnv {
        _guard: tokio::sync::MutexGuard<'static, ()>,
        path: std::path::PathBuf,
    }

    impl Drop for PaidEnv {
        fn drop(&mut self) {
            std::env::remove_var("SNAPSHOT_FILE");
            let _ = std::fs::remove_file(&self.path);
        }
    }

    async fn paid_env(fresh: bool) -> PaidEnv {
        let guard = SNAPSHOT_ENV_LOCK.lock().await;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rackcite-lane-f-snapshot-{}-{nanos}.json",
            std::process::id()
        ));
        if fresh {
            write_fresh_gh200_snapshot(&path);
        } else {
            std::fs::write(
                &path,
                br#"{"updatedAt":"2020-01-01T00:00:00Z","rows":[],"attempts":[]}"#,
            )
            .unwrap();
        }
        std::env::set_var("SNAPSHOT_FILE", &path);
        PaidEnv { _guard: guard, path }
    }

    fn base_test_cfg(monad_url: String, base_url: String, timeout_secs: u64) -> X402Config {
        X402Config {
            pay_to: x402::DEFAULT_PAY_TO.to_string(),
            facilitator_url: monad_url,
            facilitator_url_base: base_url,
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: timeout_secs,
        }
    }

    #[tokio::test]
    async fn base_eip712_payload_forwarded_byte_faithful_and_receipt_visible() {
        let _env = paid_env(true).await;
        let (monad_url, monad_mock) = spawn_mock_facilitator().await;
        let (base_url, base_mock) = spawn_mock_facilitator().await;
        // Omit network on purpose to prove PAYMENT-RESPONSE network fallback.
        *base_mock.settle_body.lock().unwrap() =
            json!({"success": true, "transaction": "0xbase_eip712_tx"});
        let srv = spawn_test_server_with_cfg(base_test_cfg(monad_url, base_url, 5)).await;
        let client = test_client();

        let requirements = srv.state.cfg.payment_requirements_for(BASE_NETWORK).unwrap();
        let key = x402::test_support::throwaway_signing_key();
        let payload = x402::test_support::base_signed_payload(&requirements, &key);
        *base_mock.verify_body.lock().unwrap() = json!({
            "isValid": true,
            "payer": payload["payload"]["authorization"]["from"]
        });
        let header = encode_base64_json(&payload);
        let resp = client
            .get(format!(
                "{}/api/quote?gpu=GH200&variant=standard&hours=168&billing=on-demand",
                srv.base
            ))
            .header("payment-signature", &header)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let payment_response_header = resp
            .headers()
            .get("payment-response")
            .expect("PAYMENT-RESPONSE header")
            .to_str()
            .unwrap()
            .to_string();
        let body: Value = resp.json().await.unwrap();

        use base64::Engine as _;
        let decoded: Value = serde_json::from_slice(
            &base64::engine::general_purpose::STANDARD
                .decode(payment_response_header)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(decoded["success"], true);
        assert_eq!(decoded["transaction"], "0xbase_eip712_tx");
        assert_eq!(decoded["network"], "eip155:8453");

        assert_eq!(body["receipt"]["network"], "eip155:8453");
        assert_eq!(body["receipt"]["txHash"], "0xbase_eip712_tx");
        assert_eq!(body["receipt"]["asset"], BASE_USDC_ASSET);
        assert_eq!(body["receipt"]["amount"], "20000");
        assert_eq!(body["receipt"]["status"], "settled");
        assert_eq!(
            body["receipt"]["payer"],
            payload["payload"]["authorization"]["from"]
        );
        assert_eq!(body["freshLiveRowCount"], 1);
        assert!(!body["quotes"].as_array().unwrap().is_empty());

        // The exact signed payload and requirements reach the Base facilitator
        // byte-faithfully; nothing goes to the Monad facilitator.
        let verify_req = base_mock
            .verify_requests
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("verify request");
        let settle_req = base_mock
            .settle_requests
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("settle request");
        for req in [&verify_req, &settle_req] {
            assert_eq!(req["x402Version"], 2);
            assert_eq!(req["paymentPayload"], payload);
            assert_eq!(req["paymentRequirements"], requirements);
            for field in [
                "from",
                "to",
                "value",
                "validAfter",
                "validBefore",
                "nonce",
            ] {
                assert_eq!(
                    req["paymentPayload"]["payload"]["authorization"][field],
                    payload["payload"]["authorization"][field],
                    "authorization.{field} changed in transit"
                );
            }
            assert_eq!(
                req["paymentPayload"]["payload"]["signature"],
                payload["payload"]["signature"]
            );
            assert_eq!(req["paymentRequirements"]["network"], "eip155:8453");
            assert_eq!(req["paymentRequirements"]["asset"], BASE_USDC_ASSET);
            assert_eq!(req["paymentRequirements"]["amount"], "20000");
            assert_eq!(req["paymentRequirements"]["extra"]["name"], "USD Coin");
            assert_eq!(req["paymentRequirements"]["extra"]["version"], "2");
        }
        assert_eq!(monad_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(monad_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(
            base_mock
                .seen_authorization_headers
                .lock()
                .unwrap()
                .iter()
                .all(|h| h.is_none()),
            "keyless facilitator must not receive an Authorization header"
        );

        // Exactly one settled receipt (no leftover settlement_attempted row)
        // and it is visible on the public receipts surfaces.
        let list = srv.state.store.list().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, "settled");
        assert_eq!(list[0].network, "eip155:8453");
        let receipts: Value = client
            .get(format!("{}/api/receipts", srv.base))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(receipts["receipts"].as_array().unwrap().iter().any(|r| {
            r["id"] == body["receipt"]["id"]
                && r["network"] == "eip155:8453"
                && r["txHash"] == "0xbase_eip712_tx"
        }));
    }

    #[tokio::test]
    async fn base_replay_is_atomic_and_clean_failures_release_payload() {
        let _env = paid_env(true).await;
        let (monad_url, monad_mock) = spawn_mock_facilitator().await;
        let (base_url, base_mock) = spawn_mock_facilitator().await;
        let srv = spawn_test_server_with_cfg(base_test_cfg(monad_url, base_url, 5)).await;
        let client = test_client();
        let url = format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base);

        // Concurrent identical Base payload: settle delay forces overlap.
        base_mock.settle_delays_ms.lock().unwrap().push_back(300);
        *base_mock.settle_body.lock().unwrap() =
            json!({"success": true, "transaction": "0xconcurrent_tx", "network": "eip155:8453"});
        let payload = payment_payload_for(BASE_NETWORK, "0xconcurrent");
        let header = encode_base64_json(&payload);
        let (r1, r2) = tokio::join!(
            client.get(&url).header("payment-signature", &header).send(),
            client.get(&url).header("payment-signature", &header).send()
        );
        let r1 = r1.unwrap();
        let r2 = r2.unwrap();
        let mut statuses = vec![r1.status().as_u16(), r2.status().as_u16()];
        statuses.sort_unstable();
        assert_eq!(statuses, vec![200, 409]);
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let conflict_body: Value = if r1.status() == 409 {
            r1.json().await.unwrap()
        } else {
            r2.json().await.unwrap()
        };
        assert_eq!(conflict_body["error"], "payment_replay_detected");
        assert_eq!(conflict_body["settlementAttempted"], true);

        // Replay after settled -> 409 with accurate flags, no second settle.
        let replay = client
            .get(&url)
            .header("payment-signature", &header)
            .send()
            .await
            .unwrap();
        assert_eq!(replay.status(), 409);
        let replay_body: Value = replay.json().await.unwrap();
        assert_eq!(replay_body["error"], "payment_replay_detected");
        assert_eq!(replay_body["settlementAttempted"], true);
        assert_eq!(replay_body["charged"], true);
        assert_eq!(replay_body["status"], "settled");
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(monad_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        let list = srv.state.store.list().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, "settled");

        // Clean settle failure: 402, no receipt left, same payload retryable.
        let before_settle = base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst);
        *base_mock.settle_body.lock().unwrap() =
            json!({"success": false, "errorReason": "insufficient funds"});
        let fail_payload = payment_payload_for(BASE_NETWORK, "0xcleanfail");
        let fail_key = x402::payment_idempotency_key(BASE_NETWORK, &fail_payload);
        let fail_header = encode_base64_json(&fail_payload);
        let r = client
            .get(&url)
            .header("payment-signature", &fail_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        assert_eq!(
            base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst),
            before_settle + 1
        );
        let list = srv.state.store.list().await.unwrap();
        assert!(list
            .iter()
            .all(|x| x.idempotency_key.as_deref() != Some(fail_key.as_str())));

        *base_mock.settle_body.lock().unwrap() =
            json!({"success": true, "transaction": "0xcleanretry", "network": "eip155:8453"});
        let retry = client
            .get(&url)
            .header("payment-signature", &fail_header)
            .send()
            .await
            .unwrap();
        assert_eq!(retry.status(), 200);
        let retry_body: Value = retry.json().await.unwrap();
        assert_eq!(retry_body["receipt"]["txHash"], "0xcleanretry");
        assert_eq!(
            base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst),
            before_settle + 2
        );

        // Verify rejection: 402, zero settle calls, no receipt for the key.
        *base_mock.verify_body.lock().unwrap() =
            json!({"isValid": false, "invalidReason": "bad sig"});
        let before_verify_fail = base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst);
        let vf_payload = payment_payload_for(BASE_NETWORK, "0xverifyfail");
        let vf_key = x402::payment_idempotency_key(BASE_NETWORK, &vf_payload);
        let r = client
            .get(&url)
            .header("payment-signature", encode_base64_json(&vf_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        assert_eq!(
            base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst),
            before_verify_fail
        );
        let list = srv.state.store.list().await.unwrap();
        assert!(list
            .iter()
            .all(|x| x.idempotency_key.as_deref() != Some(vf_key.as_str())));
    }

    #[tokio::test]
    async fn base_pending_timeout_and_5xx_reconcile_without_double_settle() {
        let _env = paid_env(true).await;
        let (monad_url, _monad_mock) = spawn_mock_facilitator().await;
        let (base_url, base_mock) = spawn_mock_facilitator().await;
        let srv = spawn_test_server_with_cfg(base_test_cfg(monad_url, base_url, 1)).await;
        let client = test_client();
        let url = format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base);

        // 1) settlement_pending with tx hash -> reconcile identical payload.
        *base_mock.settle_body.lock().unwrap() = json!({
            "success": false,
            "errorReason": "settlement_pending",
            "transaction": "0xpendingtx",
            "network": "eip155:8453",
            "payer": "0xpayer"
        });
        let pending_payload = payment_payload_for(BASE_NETWORK, "0xpending");
        let pending_key = x402::payment_idempotency_key(BASE_NETWORK, &pending_payload);
        let pending_header = encode_base64_json(&pending_payload);
        let r = client
            .get(&url)
            .header("payment-signature", &pending_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        let list = srv.state.store.list().await.unwrap();
        let rec = list
            .iter()
            .find(|x| x.idempotency_key.as_deref() == Some(pending_key.as_str()))
            .expect("pending attempt recorded");
        assert!(rec.status.starts_with("settlement_pending:"));
        assert_eq!(rec.tx_hash, "0xpendingtx");
        let pending_id = rec.id.clone();

        *base_mock.settle_body.lock().unwrap() = json!({
            "success": true,
            "transaction": "0xpendingtx",
            "network": "eip155:8453"
        });
        // Reconcile must re-POST the identical payload directly to /settle.
        // Simulate /verify now rejecting (e.g. authorization nonce already
        // consumed by the first attempt): the retry must not call /verify.
        *base_mock.verify_body.lock().unwrap() =
            json!({"isValid": false, "invalidReason": "authorization already used"});
        let r = client
            .get(&url)
            .header("payment-signature", &pending_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        *base_mock.verify_body.lock().unwrap() = json!({"isValid": true, "payer": "0xmockpayer"});
        let reqs = base_mock.settle_requests.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0], reqs[1], "reconcile must re-submit the identical body");
        let list = srv.state.store.list().await.unwrap();
        let matching: Vec<_> = list
            .iter()
            .filter(|x| x.idempotency_key.as_deref() == Some(pending_key.as_str()))
            .collect();
        assert_eq!(matching.len(), 1, "pending record updated in place, not duplicated");
        assert_eq!(matching[0].id, pending_id);
        assert_eq!(matching[0].status, "settled");
        assert_eq!(matching[0].tx_hash, "0xpendingtx");

        // 2) Facilitator timeout (>1s client timeout) -> unknown, then retry
        // identical payload reconciles and settles once.
        base_mock.settle_delays_ms.lock().unwrap().push_back(1500);
        *base_mock.settle_body.lock().unwrap() = json!({
            "success": true,
            "transaction": "0xtimeouttx",
            "network": "eip155:8453"
        });
        let timeout_payload = payment_payload_for(BASE_NETWORK, "0xtimeout");
        let timeout_key = x402::payment_idempotency_key(BASE_NETWORK, &timeout_payload);
        let timeout_header = encode_base64_json(&timeout_payload);
        let started = std::time::Instant::now();
        let r = client
            .get(&url)
            .header("payment-signature", &timeout_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        assert!(
            started.elapsed() < Duration::from_millis(1400),
            "per-call facilitator timeout must abort the slow call"
        );
        let list = srv.state.store.list().await.unwrap();
        let rec = list
            .iter()
            .find(|x| x.idempotency_key.as_deref() == Some(timeout_key.as_str()))
            .expect("unknown attempt recorded");
        assert!(rec.status.starts_with("settlement_unknown:"));
        let timeout_id = rec.id.clone();
        let before_retry = base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst);
        let verify_before_retry = base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst);
        *base_mock.verify_body.lock().unwrap() =
            json!({"isValid": false, "invalidReason": "authorization already used"});
        let r = client
            .get(&url)
            .header("payment-signature", &timeout_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(
            base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst),
            verify_before_retry,
            "timeout reconcile must not re-verify"
        );
        assert_eq!(
            base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst),
            before_retry + 1
        );
        *base_mock.verify_body.lock().unwrap() = json!({"isValid": true, "payer": "0xmockpayer"});
        let reqs = base_mock.settle_requests.lock().unwrap().clone();
        let n = reqs.len();
        assert_eq!(reqs[n - 2], reqs[n - 1]);
        let list = srv.state.store.list().await.unwrap();
        let matching: Vec<_> = list
            .iter()
            .filter(|x| x.idempotency_key.as_deref() == Some(timeout_key.as_str()))
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].id, timeout_id);
        assert_eq!(matching[0].status, "settled");
        assert_eq!(matching[0].tx_hash, "0xtimeouttx");

        // 3) HTTP 5xx -> fail closed unknown, identical retry polls and settles once.
        base_mock.settle_code.store(500, std::sync::atomic::Ordering::SeqCst);
        *base_mock.settle_body.lock().unwrap() = json!({
            "success": false,
            "errorReason": "service_unavailable",
            "transaction": "",
            "network": "eip155:8453",
            "payer": ""
        });
        let five_payload = payment_payload_for(BASE_NETWORK, "0x5xx");
        let five_key = x402::payment_idempotency_key(BASE_NETWORK, &five_payload);
        let five_header = encode_base64_json(&five_payload);
        let r = client
            .get(&url)
            .header("payment-signature", &five_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 402);
        let list = srv.state.store.list().await.unwrap();
        let rec = list
            .iter()
            .find(|x| x.idempotency_key.as_deref() == Some(five_key.as_str()))
            .expect("5xx attempt recorded");
        assert!(rec.status.starts_with("settlement_unknown:"));
        let five_id = rec.id.clone();
        base_mock.settle_code.store(200, std::sync::atomic::Ordering::SeqCst);
        *base_mock.settle_body.lock().unwrap() = json!({
            "success": true,
            "transaction": "0x5xxtx",
            "network": "eip155:8453"
        });
        let verify_before_five_retry = base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst);
        *base_mock.verify_body.lock().unwrap() =
            json!({"isValid": false, "invalidReason": "authorization already used"});
        let r = client
            .get(&url)
            .header("payment-signature", &five_header)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(
            base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst),
            verify_before_five_retry,
            "5xx reconcile must not re-verify"
        );
        *base_mock.verify_body.lock().unwrap() = json!({"isValid": true, "payer": "0xmockpayer"});
        let list = srv.state.store.list().await.unwrap();
        let matching: Vec<_> = list
            .iter()
            .filter(|x| x.idempotency_key.as_deref() == Some(five_key.as_str()))
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].id, five_id);
        assert_eq!(matching[0].status, "settled");
        assert_eq!(matching[0].tx_hash, "0x5xxtx");
        assert!(base_mock
            .seen_authorization_headers
            .lock()
            .unwrap()
            .iter()
            .all(|h| h.is_none()));
    }

    #[tokio::test]
    async fn base_mismatch_zero_calls_x_payment_fallback_cache_control_and_no_fresh_refusal() {
        let env = paid_env(true).await;
        let (monad_url, monad_mock) = spawn_mock_facilitator().await;
        let (base_url, base_mock) = spawn_mock_facilitator().await;
        let srv = spawn_test_server_with_cfg(base_test_cfg(monad_url, base_url, 5)).await;
        let client = test_client();
        let url = format!("{}/api/quote?gpu=GH200&variant=standard&hours=168", srv.base);

        // Unpaid 402: no-store cache control + both accepts unchanged.
        let unpaid = client.get(&url).send().await.unwrap();
        assert_eq!(unpaid.status(), 402);
        assert_eq!(
            unpaid
                .headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        let challenge: Value = unpaid.json().await.unwrap();
        assert_eq!(challenge["accepts"].as_array().unwrap().len(), 2);
        assert_eq!(challenge["accepts"][0]["network"], "eip155:143");
        assert_eq!(challenge["accepts"][1]["network"], "eip155:8453");

        // Requirement/type mismatches: 400 and zero facilitator calls.
        let valid = payment_payload_for(BASE_NETWORK, "0xmismatchbase");
        let mut cases: Vec<(Value, &str)> = Vec::new();
        let mut v = valid.clone();
        v["accepted"]["asset"] = json!(USDC_ASSET);
        cases.push((v, "wrong asset"));
        let mut v = valid.clone();
        v["accepted"]["amount"] = json!("10000");
        cases.push((v, "wrong accepted amount"));
        let mut v = valid.clone();
        v["accepted"]["amount"] = json!(20000);
        cases.push((v, "numeric accepted amount"));
        let mut v = valid.clone();
        v["payload"]["authorization"]["value"] = json!("10000");
        cases.push((v, "wrong auth value"));
        let mut v = valid.clone();
        v["accepted"]["payTo"] = json!("0x0000000000000000000000000000000000000001");
        cases.push((v, "wrong payTo"));
        let mut v = valid.clone();
        v["payload"]["authorization"]["to"] = json!("0x0000000000000000000000000000000000000001");
        cases.push((v, "wrong auth to"));
        let mut v = valid.clone();
        v["accepted"]["network"] = json!("eip155:1");
        cases.push((v, "unsupported network"));
        let mut v = valid.clone();
        v["x402Version"] = json!(1);
        cases.push((v, "x402Version 1"));
        let mut v = valid.clone();
        v["accepted"]["extra"]["name"] = json!("USDC");
        cases.push((v, "wrong Base EIP-712 name"));
        let mut v = valid.clone();
        v["accepted"].as_object_mut().unwrap().remove("accepted");
        v.as_object_mut().unwrap().remove("accepted");
        cases.push((v, "missing accepted"));
        let mut v = valid.clone();
        v["payload"]["authorization"]["validBefore"] = json!("bad");
        cases.push((v, "bad validBefore"));
        let mut v = valid.clone();
        v["payload"]["authorization"].as_object_mut().unwrap().remove("nonce");
        cases.push((v, "missing nonce"));
        let mut v = valid.clone();
        v["payload"]["signature"] = json!("");
        cases.push((v, "empty signature"));
        for (payload, label) in cases {
            let r = client
                .get(&url)
                .header("payment-signature", encode_base64_json(&payload))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 400, "case: {label}");
        }
        assert_eq!(base_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(monad_mock.verify_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(monad_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

        // Legacy X-PAYMENT header fallback is accepted and settles normally.
        *base_mock.settle_body.lock().unwrap() =
            json!({"success": true, "transaction": "0xxpaymenttx", "network": "eip155:8453"});
        let xp_payload = payment_payload_for(BASE_NETWORK, "0xxpayment");
        let r = client
            .get(&url)
            .header("x-payment", encode_base64_json(&xp_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let body: Value = r.json().await.unwrap();
        assert_eq!(body["receipt"]["network"], "eip155:8453");
        assert_eq!(body["receipt"]["txHash"], "0xxpaymenttx");
        assert_eq!(base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // No fresh live-api row: 503 before settlement, no receipt, no settle.
        std::fs::write(
            &env.path,
            br#"{"updatedAt":"2020-01-01T00:00:00Z","rows":[],"attempts":[]}"#,
        )
        .unwrap();
        *base_mock.verify_body.lock().unwrap() = json!({"isValid": true, "payer": "0xpayer"});
        let before_settle = base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst);
        let nf_payload = payment_payload_for(BASE_NETWORK, "0xnofresh");
        let nf_key = x402::payment_idempotency_key(BASE_NETWORK, &nf_payload);
        let r = client
            .get(&url)
            .header("payment-signature", encode_base64_json(&nf_payload))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 503);
        let body: Value = r.json().await.unwrap();
        assert_eq!(body["error"], "no_fresh_live_rows");
        assert_eq!(body["charged"], false);
        assert_eq!(body["settlementAttempted"], false);
        assert_eq!(
            base_mock.settle_calls.load(std::sync::atomic::Ordering::SeqCst),
            before_settle
        );
        let list = srv.state.store.list().await.unwrap();
        assert!(list
            .iter()
            .all(|x| x.idempotency_key.as_deref() != Some(nf_key.as_str())));
    }

    #[tokio::test]
    async fn index402_verify_file_serves_exact_hash_and_unknown_well_known_404() {
        let srv = spawn_test_server().await;
        let client = test_client();
        std::env::remove_var("402INDEX_VERIFY_HASH");
        let resp = client
            .get(format!("{}/.well-known/402index-verify.txt", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let content_type = resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(content_type.starts_with("text/plain"), "content-type {content_type}");
        let body = resp.text().await.unwrap();
        assert_eq!(body, DEFAULT_402INDEX_VERIFY_HASH);
        assert_eq!(body.len(), 64);
        assert!(body.chars().all(|c| c.is_ascii_hexdigit()));

        let unknown = client
            .get(format!("{}/.well-known/unknown-verify.txt", srv.base))
            .send()
            .await
            .unwrap();
        assert_eq!(unknown.status(), 404);
        let unknown_body: Value = unknown.json().await.unwrap();
        assert_eq!(unknown_body["error"], "not_found");

        let spec = build_openapi();
        assert!(spec["paths"]["/.well-known/402index-verify.txt"]["get"].is_object());
    }
}
