use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::compare::{now_rfc3339, rfc3339_from_unix, QuoteRow};

const DEFAULT_GATEWAY_URL: &str = "https://tool.sieralabs.com";
const DEFAULT_INTERVAL_SECS: u64 = 21_600;
const DEFAULT_SNAPSHOT_FILE: &str = "data/snapshot.json";
const FETCH_TIMEOUT_SECS: u64 = 30;
const MAX_STORED_ATTEMPTS: usize = 200;

const LAMBDA_SOURCE_URL: &str = "https://lambda.com/pricing";
const VAST_SOURCE_URL: &str = "https://aliteq.com/vast-ai-pricing";
const USER_AGENT: &str = "rackcite/0.1";

#[derive(Clone)]
pub struct GatewayConfig {
    pub gateway_url: String,
    pub api_key: Option<String>,
    pub refresh_interval_secs: u64,
    pub snapshot_file: PathBuf,
    pub admin_token: Option<String>,
}

impl std::fmt::Debug for GatewayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayConfig")
            .field("gateway_url", &self.gateway_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("refresh_interval_secs", &self.refresh_interval_secs)
            .field("snapshot_file", &self.snapshot_file)
            .field("admin_token", &self.admin_token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl GatewayConfig {
    pub fn from_env() -> Self {
        let gateway_url = non_empty_env("RESEARCH_GATEWAY_URL")
            .unwrap_or_else(|| DEFAULT_GATEWAY_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let api_key = non_empty_env("RESEARCH_GATEWAY_KEY").or_else(|| {
            non_empty_env("RESEARCH_GATEWAY_KEY_FILE")
                .and_then(|p| read_key_file(Path::new(&p)))
        });
        let refresh_interval_secs = std::env::var("SNAPSHOT_REFRESH_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_INTERVAL_SECS);
        let snapshot_file = non_empty_env("SNAPSHOT_FILE")
            .unwrap_or_else(|| DEFAULT_SNAPSHOT_FILE.to_string());
        let admin_token = non_empty_env("SNAPSHOT_ADMIN_TOKEN");

        Self {
            gateway_url,
            api_key,
            refresh_interval_secs,
            snapshot_file: PathBuf::from(snapshot_file),
            admin_token,
        }
    }

    pub fn configured(&self) -> bool {
        self.api_key.as_deref().map(|k| !k.trim().is_empty()).unwrap_or(false)
    }
}

fn valid_kv_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Parse a key file that is either a raw key or `name=value` lines.
/// Prefers the `sekar=` entry among valid `name=value` lines, otherwise the first valid one.
/// A single line is treated as raw when its name is invalid or its value is only `=` padding
/// (e.g. base64 keys like `dGVzdA==` or `dGVzdDE=`), except an empty `sekar=`, so
/// `sekar=abc==` still yields `abc==`.
fn parse_key_file_content(content: &str) -> Option<String> {
    let lines: Vec<&str> = content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }

    if lines.len() == 1 {
        let line = lines[0];
        let Some((raw_name, raw_value)) = line.split_once('=') else {
            return Some(line.to_string());
        };
        let name = raw_name.trim();
        let value = raw_value.trim();
        if !valid_kv_name(name) {
            return Some(line.to_string());
        }
        if value.is_empty() {
            return if name == "sekar" {
                None
            } else {
                Some(line.to_string())
            };
        }
        if value.chars().all(|c| c == '=') {
            return Some(line.to_string());
        }
        return Some(value.to_string());
    }

    let mut kvs = Vec::new();
    for line in &lines {
        if let Some((raw_name, raw_value)) = line.split_once('=') {
            let name = raw_name.trim();
            let value = raw_value.trim();
            if valid_kv_name(name) && !value.is_empty() {
                kvs.push((name, value));
            }
        }
    }
    kvs.iter()
        .find(|(name, _)| *name == "sekar")
        .or_else(|| kvs.first())
        .map(|(_, value)| (*value).to_string())
}

fn read_key_file(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    parse_key_file_content(&raw)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshAttempt {
    pub provider: String,
    pub ok: bool,
    #[serde(default)]
    pub evidence_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    pub checked_at: String,
    pub source_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotData {
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub rows: Vec<QuoteRow>,
    #[serde(default)]
    pub attempts: Vec<RefreshAttempt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshReport {
    pub ok: bool,
    pub updated_rows: usize,
    pub attempts: Vec<RefreshAttempt>,
}

/// File-backed snapshot store with mutex serialization and atomic temp-file + rename writes.
#[derive(Clone)]
pub struct SnapshotStore {
    path: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
    refresh_lock: Arc<Mutex<()>>,
}

impl SnapshotStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Arc::new(path.into()),
            lock: Arc::new(Mutex::new(())),
            refresh_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn from_env() -> Self {
        let path = non_empty_env("SNAPSHOT_FILE")
            .unwrap_or_else(|| DEFAULT_SNAPSHOT_FILE.to_string());
        Self::new(path)
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    /// Fail-soft load: missing, unreadable, or corrupt files yield an empty snapshot.
    pub async fn load(&self) -> SnapshotData {
        let _guard = self.lock.lock().await;
        self.load_inner().await
    }

    async fn load_inner(&self) -> SnapshotData {
        match tokio::fs::read_to_string(self.path()).await {
            Ok(raw) => serde_json::from_str::<SnapshotData>(&raw).unwrap_or_default(),
            Err(_) => SnapshotData::default(),
        }
    }

    /// Merge upserted rows and new attempts into the persisted snapshot atomically.
    async fn record(
        &self,
        upsert_rows: &[QuoteRow],
        new_attempts: &[RefreshAttempt],
    ) -> Result<(), String> {
        let _guard = self.lock.lock().await;
        let mut data = self.load_inner().await;

        for fresh in upsert_rows {
            let found = data.rows.iter_mut().find(|row| {
                row.provider.eq_ignore_ascii_case(&fresh.provider)
                    && row.variant.eq_ignore_ascii_case(&fresh.variant)
                    && row.billing.eq_ignore_ascii_case(&fresh.billing)
            });
            match found {
                Some(slot) => *slot = fresh.clone(),
                None => data.rows.push(fresh.clone()),
            }
        }

        data.attempts.extend(new_attempts.iter().cloned());
        if data.attempts.len() > MAX_STORED_ATTEMPTS {
            let excess = data.attempts.len() - MAX_STORED_ATTEMPTS;
            data.attempts.drain(..excess);
        }
        data.updated_at = now_rfc3339();

        self.write_inner(&data).await
    }

    async fn write_inner(&self, data: &SnapshotData) -> Result<(), String> {
        if let Some(dir) = self.path().parent() {
            if !dir.as_os_str().is_empty() {
                tokio::fs::create_dir_all(dir).await.map_err(|e| {
                    format!("failed to create snapshot dir {}: {e}", dir.display())
                })?;
            }
        }

        static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = PathBuf::from(format!(
            "{}.{}.{}.{}.tmp",
            self.path().to_string_lossy(),
            std::process::id(),
            nanos,
            seq
        ));

        let mut bytes = serde_json::to_vec_pretty(data)
            .map_err(|e| format!("failed to serialize snapshot: {e}"))?;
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
                .open(&tmp_path)
                .await
                .map_err(|e| format!("failed to create temp snapshot file: {e}"))?;
            file.write_all(&bytes)
                .await
                .map_err(|e| format!("failed to write temp snapshot file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("failed to sync temp snapshot file: {e}"))?;
            Ok::<(), String>(())
        }
        .await;
        if let Err(err) = write_result {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err);
        }
        if let Err(err) = tokio::fs::rename(&tmp_path, self.path()).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(format!("failed to atomically replace snapshot file: {err}"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminAuth {
    Ok,
    NotConfigured,
    Unauthorized,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn admin_authorized(
    configured_token: Option<&str>,
    provided: Option<&str>,
) -> AdminAuth {
    let Some(expected) = configured_token.map(str::trim).filter(|t| !t.is_empty()) else {
        return AdminAuth::NotConfigured;
    };
    let Some(given) = provided else {
        return AdminAuth::Unauthorized;
    };
    if constant_time_eq(expected.as_bytes(), given.as_bytes()) {
        AdminAuth::Ok
    } else {
        AdminAuth::Unauthorized
    }
}

fn valid_price(p: f64) -> bool {
    p.is_finite() && (0.5..=15.0).contains(&p)
}

/// Take a leading decimal number from `s`, returning the value and the remaining slice.
fn take_number(s: &str) -> Option<(f64, &str)> {
    let end = s
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit() || *c == '.')
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    if end == 0 {
        return None;
    }
    let val = s[..end].parse::<f64>().ok()?;
    Some((val, &s[end..]))
}

fn dollar_prices_in_text(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find('$') {
        let after = rest[pos + 1..].trim_start();
        if let Some((val, _)) = take_number(after) {
            out.push(val);
        }
        rest = &rest[pos + 1..];
    }
    out
}

/// `Typical` cell (fixed index 3: GPU, VRAM, From, Typical, ...) in the first markdown table
/// row containing `row_marker`, ignoring only optional outer `|` delimiters and preserving
/// empty interior cells. Must itself be a `$`-price; never falls back to other cells such as
/// spot prices.
fn table_row_typical_price(markdown: &str, row_marker: &str) -> Option<(f64, String)> {
    for line in markdown.lines() {
        if !line.contains(row_marker) {
            continue;
        }
        let trimmed = line.trim();
        let cells = trimmed.strip_prefix('|').unwrap_or(trimmed);
        let cells = cells.strip_suffix('|').unwrap_or(cells);
        let cell = cells.split('|').map(str::trim).nth(3)?;
        let after_dollar = cell.strip_prefix('$')?.trim_start();
        return take_number(after_dollar)
            .map(|(v, _)| v)
            .filter(|p| valid_price(*p))
            .map(|p| (p, line.trim().to_string()));
    }
    None
}

/// Lambda official H100 SXM price and exact matched row passage: only inside the
/// "Instances pricing" section, first row containing "HGX H100", last `$` price on
/// that line. Stops at the next heading or horizontal-rule section boundary.
pub fn parse_lambda_h100_sxm(markdown: &str) -> Option<(f64, String)> {
    let mut after_heading = false;
    for line in markdown.lines() {
        if !after_heading {
            if line.contains("Instances pricing") {
                after_heading = true;
            }
            continue;
        }
        let trimmed = line.trim();
        let is_rule = trimmed.len() >= 3
            && trimmed
                .chars()
                .all(|c| c == '-' || c == '*' || c == '_');
        if trimmed.starts_with('#') || is_rule {
            break;
        }
        if line.contains("HGX H100") {
            return dollar_prices_in_text(line)
                .last()
                .copied()
                .filter(|p| valid_price(*p))
                .map(|p| (p, line.trim().to_string()));
        }
    }
    None
}

/// Vast.ai typical H100 (price, passage) pairs from Aliteq prose and table.
/// SXM typical comes from prose; PCIe typical is only trusted when the SXM table-row
/// typical matches the prose typical within 0.005.
pub type ParsedPrice = Option<(f64, String)>;

pub fn parse_vast_typical(markdown: &str) -> (ParsedPrice, ParsedPrice) {
    let sxm_prose = parse_vast_prose_sxm(markdown).filter(|(p, _)| valid_price(*p));
    let sxm_table = table_row_typical_price(markdown, "[H100 SXM]");
    let pcie_table = table_row_typical_price(markdown, "[H100 PCIE]");

    let pcie = match (&sxm_prose, &sxm_table, pcie_table) {
        (Some((prose, _)), Some((table, _)), Some(pcie))
            if (table - prose).abs() <= 0.005 =>
        {
            Some(pcie)
        }
        _ => None,
    };
    (sxm_prose, pcie)
}

fn parse_vast_prose_sxm(markdown: &str) -> Option<(f64, String)> {
    let marker = "H100 SXM rents on demand from $";
    for line in markdown.lines() {
        let Some(start) = line.find(marker) else {
            continue;
        };
        let rest = &line[start + marker.len()..];
        let (_, rest) = take_number(rest)?;
        let rest = rest.trim_start().strip_prefix("an hour")?.trim_start();
        let rest = rest.strip_prefix("(typical")?.trim_start().strip_prefix('$')?;
        let (typical, _) = take_number(rest)?;
        return Some((typical, line.trim().to_string()));
    }
    None
}

struct GatewayPage {
    markdown: String,
    fetched_at_unix: u64,
    evidence_id: Option<String>,
    request_id: Option<String>,
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

async fn fetch_via_gateway(
    cfg: &GatewayConfig,
    client: &reqwest::Client,
    source_url: &str,
) -> Result<GatewayPage, String> {
    let endpoint = format!("{}/v1/research/fetch", cfg.gateway_url.trim_end_matches('/'));
    let key = cfg.api_key.as_deref().unwrap_or_default();
    let payload = json!({
        "url": source_url,
        "max_age_s": 0,
        "max_chars": 50000,
    });

    let work = async {
        let response = client
            .post(&endpoint)
            .header("Authorization", format!("Bearer {key}"))
            .header("User-Agent", USER_AGENT)
            .json(&payload)
            .timeout(Duration::from_secs(FETCH_TIMEOUT_SECS))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    format!("gateway request timed out after {FETCH_TIMEOUT_SECS}s")
                } else {
                    "gateway transport error".to_string()
                }
            })?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!("gateway HTTP status {}", status.as_u16()));
        }

        let body: Value = response
            .json()
            .await
            .map_err(|_| "gateway response JSON decode failed".to_string())?;
        let markdown = body
            .get("markdown")
            .and_then(Value::as_str)
            .ok_or_else(|| "gateway response missing markdown".to_string())?
            .to_string();
        let fetched_at_unix = body
            .get("fetched_at")
            .and_then(Value::as_u64)
            .ok_or_else(|| "gateway response missing fetched_at".to_string())?;

        Ok(GatewayPage {
            markdown,
            fetched_at_unix,
            evidence_id: non_empty_str(body.get("evidence_id")),
            request_id: non_empty_str(body.get("request_id")),
        })
    };

    match tokio::time::timeout(Duration::from_secs(FETCH_TIMEOUT_SECS), work).await {
        Ok(res) => res,
        Err(_) => Err(format!("gateway fetch timed out after {FETCH_TIMEOUT_SECS}s")),
    }
}

struct SourceResult {
    rows: Vec<QuoteRow>,
    attempt: RefreshAttempt,
}

fn attempt_from_page(
    provider: &str,
    source_url: &str,
    page: Option<&GatewayPage>,
    checked_at: &str,
) -> RefreshAttempt {
    RefreshAttempt {
        provider: provider.to_string(),
        ok: false,
        evidence_id: page.and_then(|p| p.evidence_id.clone()),
        request_id: page.and_then(|p| p.request_id.clone()),
        checked_at: checked_at.to_string(),
        source_url: source_url.to_string(),
        error: None,
    }
}

async fn refresh_lambda(
    cfg: &GatewayConfig,
    client: &reqwest::Client,
) -> SourceResult {
    match fetch_via_gateway(cfg, client, LAMBDA_SOURCE_URL).await {
        Ok(page) => {
            let checked_at = rfc3339_from_unix(page.fetched_at_unix);
            let mut attempt =
                attempt_from_page("Lambda", LAMBDA_SOURCE_URL, Some(&page), &checked_at);
            if let Some((price, passage)) = parse_lambda_h100_sxm(&page.markdown) {
                if page.evidence_id.is_none() {
                    attempt.error =
                        Some("evidence_id missing in gateway response; row accepted".to_string());
                }
                attempt.ok = true;
                let row = QuoteRow {
                    provider: "Lambda".to_string(),
                    gpu: "H100".to_string(),
                    variant: "SXM".to_string(),
                    billing: "on-demand".to_string(),
                    price_per_hour_usd: price,
                    source_url: LAMBDA_SOURCE_URL.to_string(),
                    checked_at: checked_at.clone(),
                    source_type: "gateway-evidence".to_string(),
                    source_passage: passage,
                    source_passage_kind: "provider-page".to_string(),
                    evidence_id: page.evidence_id.clone(),
                    request_id: page.request_id.clone(),
                };
                SourceResult { rows: vec![row], attempt }
            } else {
                attempt.error =
                    Some("parse_failed: HGX H100 SXM price not found or out of range".to_string());
                SourceResult { rows: Vec::new(), attempt }
            }
        }
        Err(err) => {
            let mut attempt =
                attempt_from_page("Lambda", LAMBDA_SOURCE_URL, None, &now_rfc3339());
            attempt.error = Some(err);
            SourceResult { rows: Vec::new(), attempt }
        }
    }
}

async fn refresh_vast(
    cfg: &GatewayConfig,
    client: &reqwest::Client,
) -> SourceResult {
    match fetch_via_gateway(cfg, client, VAST_SOURCE_URL).await {
        Ok(page) => {
            let checked_at = rfc3339_from_unix(page.fetched_at_unix);
            let mut attempt =
                attempt_from_page("Vast.ai", VAST_SOURCE_URL, Some(&page), &checked_at);
            let (sxm, pcie) = parse_vast_typical(&page.markdown);
            let partial = sxm.is_none() || pcie.is_none();
            let mut rows = Vec::new();
            for (variant, parsed_opt) in [("SXM", sxm), ("PCIe", pcie)] {
                if let Some((price, passage)) = parsed_opt {
                    rows.push(QuoteRow {
                        provider: "Vast.ai".to_string(),
                        gpu: "H100".to_string(),
                        variant: variant.to_string(),
                        billing: "on-demand".to_string(),
                        price_per_hour_usd: price,
                        source_url: VAST_SOURCE_URL.to_string(),
                        checked_at: checked_at.clone(),
                        source_type: "gateway-evidence".to_string(),
                        source_passage: passage,
                        source_passage_kind: "provider-page".to_string(),
                        evidence_id: page.evidence_id.clone(),
                        request_id: page.request_id.clone(),
                    });
                }
            }
            if rows.is_empty() {
                attempt.error = Some(
                    "parse_failed: no trusted H100 SXM/PCIe typical prices found".to_string(),
                );
            } else {
                attempt.ok = true;
                if page.evidence_id.is_none() {
                    attempt.error =
                        Some("evidence_id missing in gateway response; row accepted".to_string());
                } else if partial {
                    attempt.error = Some(
                        "partial parse: one variant missing or unverified; previous row kept"
                            .to_string(),
                    );
                }
            }
            SourceResult { rows, attempt }
        }
        Err(err) => {
            let mut attempt =
                attempt_from_page("Vast.ai", VAST_SOURCE_URL, None, &now_rfc3339());
            attempt.error = Some(err);
            SourceResult { rows: Vec::new(), attempt }
        }
    }
}

/// Refresh Lambda SXM and Vast.ai (via Aliteq) typical rows independently and fail-soft.
/// Previous rows are kept on any fetch or parse failure.
pub async fn refresh_once(
    cfg: &GatewayConfig,
    store: &SnapshotStore,
    client: &reqwest::Client,
) -> RefreshReport {
    let _guard = store.refresh_lock.lock().await;

    if !cfg.configured() {
        let attempt = RefreshAttempt {
            provider: "all".to_string(),
            ok: false,
            evidence_id: None,
            request_id: None,
            checked_at: now_rfc3339(),
            source_url: String::new(),
            error: Some("gateway_not_configured".to_string()),
        };
        if let Err(err) = store.record(&[], std::slice::from_ref(&attempt)).await {
            eprintln!("snapshot refresh: failed to persist unconfigured attempt: {err}");
        }
        return RefreshReport {
            ok: false,
            updated_rows: 0,
            attempts: vec![attempt],
        };
    }

    let lambda = refresh_lambda(cfg, client).await;
    let vast = refresh_vast(cfg, client).await;

    let mut new_rows = Vec::new();
    new_rows.extend(lambda.rows);
    new_rows.extend(vast.rows);
    let mut attempts = vec![lambda.attempt, vast.attempt];
    let updated_rows = new_rows.len();

    match store.record(&new_rows, &attempts).await {
        Ok(()) => RefreshReport {
            ok: updated_rows > 0,
            updated_rows,
            attempts,
        },
        Err(err) => {
            eprintln!("snapshot refresh: failed to persist snapshot: {err}");
            let persist_msg = format!("snapshot persistence failed: {err}");
            for attempt in &mut attempts {
                attempt.ok = false;
                attempt.error = Some(match attempt.error.take() {
                    Some(existing) => format!("{existing}; {persist_msg}"),
                    None => persist_msg.clone(),
                });
            }
            RefreshReport {
                ok: false,
                updated_rows: 0,
                attempts,
            }
        }
    }
}

/// Public `/status` fragment. Never includes API keys or admin tokens.
pub async fn status_json(cfg: &GatewayConfig, store: &SnapshotStore) -> Value {
    let data = store.load().await;
    let mut seen = HashSet::new();
    let mut latest = Vec::new();
    for attempt in data.attempts.iter().rev() {
        if seen.insert(attempt.provider.clone()) {
            latest.push(attempt.clone());
        }
    }
    latest.sort_by(|a, b| a.provider.cmp(&b.provider));

    json!({
        "configured": cfg.configured(),
        "gatewayUrl": cfg.gateway_url,
        "refreshIntervalSecs": cfg.refresh_interval_secs,
        "snapshotFileRows": data.rows.len(),
        "lastUpdatedAt": if data.updated_at.is_empty() {
            Value::Null
        } else {
            Value::String(data.updated_at)
        },
        "attempts": latest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const LAMBDA_FIXTURE: &str = "\
## 1-Click Clusters

| GPU | Price |
| NVIDIA B200 | $6.69 |
| NVIDIA HGX H100 | $19.99 |

## Instances pricing

| Plan | VRAM/GPU | vCPUs | RAM | STORAGE | PRICE/GPU/HR* |
| --- | --- | --- | --- | --- | --- |
| NVIDIA HGX H100 | 80 GB | 208 | 1800 GiB | 22 TiB SSD | $4.59 |
| NVIDIA A100 | 80 GB | 64 | 200 GiB | 4 TiB SSD | $2.49 |
";

    const ALITEQ_FIXTURE: &str = "\
As of Dec 24, 2026, 10:20 UTC, an H100 SXM rents on demand from $1.60 an hour (typical $2.67).

| GPU | VRAM | From | Typical | Spot from | Spot typical | Offers | Link |
| [H100 SXM](https://aliteq.com/gpus/h100-sxm) | 80 GB | $1.60 | $2.67 | $0.44 | $1.67 | 21 | [Rent](https://aliteq.com) |
| [H100 PCIE](https://aliteq.com/gpus/h100-pcie) | 80 GB | $2.44 | $2.54 | $0.67 | $1.60 | 13 | [Rent](https://aliteq.com) |
";

    const LAMBDA_ROW_LINE: &str =
        "| NVIDIA HGX H100 | 80 GB | 208 | 1800 GiB | 22 TiB SSD | $4.59 |";
    const VAST_SXM_PROSE_LINE: &str =
        "As of Dec 24, 2026, 10:20 UTC, an H100 SXM rents on demand from $1.60 an hour (typical $2.67).";
    const VAST_PCIE_ROW_LINE: &str =
        "| [H100 PCIE](https://aliteq.com/gpus/h100-pcie) | 80 GB | $2.44 | $2.54 | $0.67 | $1.60 | 13 | [Rent](https://aliteq.com) |";

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rackcite-gw-test-{tag}-{}-{nanos}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_config() -> GatewayConfig {
        GatewayConfig {
            gateway_url: DEFAULT_GATEWAY_URL.to_string(),
            api_key: None,
            refresh_interval_secs: DEFAULT_INTERVAL_SECS,
            snapshot_file: PathBuf::from(DEFAULT_SNAPSHOT_FILE),
            admin_token: None,
        }
    }

    #[test]
    fn lambda_parser_ignores_clusters_and_parses_hgx_h100() {
        assert_eq!(
            parse_lambda_h100_sxm(LAMBDA_FIXTURE),
            Some((4.59, LAMBDA_ROW_LINE.to_string()))
        );

        let padded =
            LAMBDA_FIXTURE.replace(LAMBDA_ROW_LINE, &format!("  {LAMBDA_ROW_LINE}  "));
        assert_eq!(
            parse_lambda_h100_sxm(&padded),
            Some((4.59, LAMBDA_ROW_LINE.to_string()))
        );

        // Row before Instances pricing must not match.
        let before_only = "| NVIDIA HGX H100 | 80 GB | 208 | 1800 GiB | 22 TiB SSD | $4.59 |\n## Instances pricing\n";
        assert_eq!(parse_lambda_h100_sxm(before_only), None);

        // Missing HGX H100 row.
        let missing = "## Instances pricing\n| NVIDIA A100 | 80 GB | $2.49 |\n";
        assert_eq!(parse_lambda_h100_sxm(missing), None);

        // Out-of-range prices rejected.
        let too_low = "## Instances pricing\n| NVIDIA HGX H100 | $0.10 |\n";
        let too_high = "## Instances pricing\n| NVIDIA HGX H100 | $99.00 |\n";
        assert_eq!(parse_lambda_h100_sxm(too_low), None);
        assert_eq!(parse_lambda_h100_sxm(too_high), None);
        assert_eq!(parse_lambda_h100_sxm("garbage text"), None);
    }

    #[test]
    fn lambda_parser_stops_at_next_section_boundary() {
        let later_cluster_section = "\
## Instances pricing

| Plan | PRICE/GPU/HR* |
| NVIDIA A100 | $2.49 |

## Cluster pricing
| NVIDIA HGX H100 | $19.99 |
";
        assert_eq!(parse_lambda_h100_sxm(later_cluster_section), None);

        let after_horizontal_rule = "\
## Instances pricing
| NVIDIA A100 | $2.49 |
---
## Reserved
| NVIDIA HGX H100 | $4.59 |
";
        assert_eq!(parse_lambda_h100_sxm(after_horizontal_rule), None);

        // HGX H100 inside Instances pricing still wins before a later section.
        assert_eq!(
            parse_lambda_h100_sxm(LAMBDA_FIXTURE),
            Some((4.59, LAMBDA_ROW_LINE.to_string()))
        );
    }

    #[test]
    fn vast_parser_happy_path_mismatch_and_garbage() {
        let (sxm, pcie) = parse_vast_typical(ALITEQ_FIXTURE);
        assert_eq!(sxm, Some((2.67, VAST_SXM_PROSE_LINE.to_string())));
        assert_eq!(pcie, Some((2.54, VAST_PCIE_ROW_LINE.to_string())));

        let padded = ALITEQ_FIXTURE
            .replace(VAST_SXM_PROSE_LINE, &format!("  {VAST_SXM_PROSE_LINE}  "))
            .replace(VAST_PCIE_ROW_LINE, &format!("\t{VAST_PCIE_ROW_LINE}  "));
        let (padded_sxm, padded_pcie) = parse_vast_typical(&padded);
        assert_eq!(padded_sxm, Some((2.67, VAST_SXM_PROSE_LINE.to_string())));
        assert_eq!(padded_pcie, Some((2.54, VAST_PCIE_ROW_LINE.to_string())));

        // SXM table typical disagrees with prose typical -> PCIe untrusted, SXM kept.
        let mismatch = ALITEQ_FIXTURE.replace(
            "| $1.60 | $2.67 |",
            "| $1.60 | $2.90 |",
        );
        let (sxm_bad_tbl, pcie_bad_tbl) = parse_vast_typical(&mismatch);
        assert_eq!(
            sxm_bad_tbl,
            Some((2.67, VAST_SXM_PROSE_LINE.to_string()))
        );
        assert_eq!(pcie_bad_tbl, None);

        assert_eq!(parse_vast_typical("not a pricing page"), (None, None));
        assert_eq!(parse_vast_typical(""), (None, None));

        // Out-of-range PCIe typical rejected even when SXM matches.
        let high_pcie = ALITEQ_FIXTURE.replace("$2.44 | $2.54", "$2.44 | $25.54");
        let (high_sxm, high_pcie) = parse_vast_typical(&high_pcie);
        assert_eq!(high_sxm, Some((2.67, VAST_SXM_PROSE_LINE.to_string())));
        assert_eq!(high_pcie, None);
    }

    #[test]
    fn vast_parser_missing_or_dash_typical_never_falls_back_to_spot() {
        // PCIe typical is a dash while spot typical is $1.60; SXM prose and row are valid.
        let dash_pcie = ALITEQ_FIXTURE.replace(
            "| [H100 PCIE](https://aliteq.com/gpus/h100-pcie) | 80 GB | $2.44 | $2.54 | $0.67 | $1.60 | 13 | [Rent](https://aliteq.com) |",
            "| [H100 PCIE](https://aliteq.com/gpus/h100-pcie) | 80 GB | $2.44 | — | $0.67 | $1.60 | 13 | [Rent](https://aliteq.com) |",
        );
        assert_eq!(
            parse_vast_typical(&dash_pcie),
            (Some((2.67, VAST_SXM_PROSE_LINE.to_string())), None)
        );

        let non_dollar_pcie = ALITEQ_FIXTURE.replace(
            "| $2.44 | $2.54 | $0.67 |",
            "| $2.44 | n/a | $0.67 |",
        );
        assert_eq!(
            parse_vast_typical(&non_dollar_pcie),
            (Some((2.67, VAST_SXM_PROSE_LINE.to_string())), None)
        );

        // SXM table typical is a dash: PCIe must not be trusted via spot fallback either.
        let dash_sxm = ALITEQ_FIXTURE.replace(
            "| $1.60 | $2.67 | $0.44 |",
            "| $1.60 | — | $0.44 |",
        );
        assert_eq!(
            parse_vast_typical(&dash_sxm),
            (Some((2.67, VAST_SXM_PROSE_LINE.to_string())), None)
        );
    }

    #[test]
    fn vast_parser_empty_typical_cell_never_falls_back_to_spot() {
        let empty_pcie = ALITEQ_FIXTURE.replace(
            "| [H100 PCIE](https://aliteq.com/gpus/h100-pcie) | 80 GB | $2.44 | $2.54 | $0.67 | $1.60 | 13 | [Rent](https://aliteq.com) |",
            "| [H100 PCIE](https://aliteq.com/gpus/h100-pcie) | 80 GB | $2.44 |  | $0.67 | $1.60 | 13 | [Rent](https://aliteq.com) |",
        );
        assert_eq!(
            parse_vast_typical(&empty_pcie),
            (Some((2.67, VAST_SXM_PROSE_LINE.to_string())), None)
        );
    }

    #[test]
    fn admin_auth_states() {
        assert_eq!(admin_authorized(None, None), AdminAuth::NotConfigured);
        assert_eq!(
            admin_authorized(Some("   "), Some("x")),
            AdminAuth::NotConfigured
        );
        assert_eq!(
            admin_authorized(Some("secret-token"), None),
            AdminAuth::Unauthorized
        );
        assert_eq!(
            admin_authorized(Some("secret-token"), Some("wrong")),
            AdminAuth::Unauthorized
        );
        assert_eq!(
            admin_authorized(Some("secret-token"), Some("secret-token-longer")),
            AdminAuth::Unauthorized
        );
        assert_eq!(
            admin_authorized(Some("secret-token"), Some("secret-token")),
            AdminAuth::Ok
        );
    }

    #[test]
    fn key_file_parsing_raw_kv_sekar_and_missing() {
        let dir = temp_dir("keyfile");

        let raw_path = dir.join("raw.key");
        std::fs::write(&raw_path, "raw-api-key-123\n").unwrap();
        assert_eq!(read_key_file(&raw_path), Some("raw-api-key-123".to_string()));

        let kv_path = dir.join("kv.env");
        std::fs::write(
            &kv_path,
            "other=first-key\nsekar=preferred-key\nanother=third-key\n",
        )
        .unwrap();
        assert_eq!(
            read_key_file(&kv_path),
            Some("preferred-key".to_string())
        );

        let kv_no_sekar = dir.join("kv2.env");
        std::fs::write(&kv_no_sekar, "# comment\nfoo = value-one\nbar=two\n").unwrap();
        assert_eq!(read_key_file(&kv_no_sekar), Some("value-one".to_string()));

        let empty_val = dir.join("empty.env");
        std::fs::write(&empty_val, "sekar=\n").unwrap();
        assert_eq!(read_key_file(&empty_val), None);

        // Single-line base64 key with '=' padding must be treated as raw, not name=value.
        let padded_raw = dir.join("padded-raw.key");
        std::fs::write(&padded_raw, "dGVzdA==\n").unwrap();
        assert_eq!(read_key_file(&padded_raw), Some("dGVzdA==".to_string()));

        // sekar= with padded base64 value keeps the padding.
        let sekar_padded = dir.join("sekar-padded.env");
        std::fs::write(&sekar_padded, "sekar=abc==\n").unwrap();
        assert_eq!(read_key_file(&sekar_padded), Some("abc==".to_string()));

        // Invalid name charset on a single '=' line is also a raw key.
        let invalid_name = dir.join("invalid-name.key");
        std::fs::write(&invalid_name, "abc.def=xyz\n").unwrap();
        assert_eq!(read_key_file(&invalid_name), Some("abc.def=xyz".to_string()));

        assert_eq!(read_key_file(&dir.join("does-not-exist.key")), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_file_single_trailing_equals_padding_is_raw() {
        let dir = temp_dir("keyfile-single-padding");
        let single_padded = dir.join("single-padded.key");
        std::fs::write(&single_padded, "dGVzdDE=\n").unwrap();
        assert_eq!(
            read_key_file(&single_padded),
            Some("dGVzdDE=".to_string())
        );

        let empty_sekar = dir.join("empty-sekar.env");
        std::fs::write(&empty_sekar, "sekar=\n").unwrap();
        assert_eq!(read_key_file(&empty_sekar), None);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn snapshot_store_roundtrip_and_corrupt_fail_soft() {
        let dir = temp_dir("store");
        let path = dir.join("nested/snapshot.json");
        let store = SnapshotStore::new(&path);

        let empty = store.load().await;
        assert!(empty.rows.is_empty() && empty.attempts.is_empty());

        let mut row = QuoteRow {
            provider: "Lambda".to_string(),
            gpu: "H100".to_string(),
            variant: "SXM".to_string(),
            billing: "on-demand".to_string(),
            price_per_hour_usd: 4.59,
            source_url: LAMBDA_SOURCE_URL.to_string(),
            checked_at: "2026-12-24T10:00:00Z".to_string(),
            source_type: "gateway-evidence".to_string(),
            source_passage: String::new(),
            source_passage_kind: String::new(),
            evidence_id: Some("ev_ea23ad8a07d6".to_string()),
            request_id: Some("req_abc".to_string()),
        };
        let attempt = RefreshAttempt {
            provider: "Lambda".to_string(),
            ok: true,
            evidence_id: Some("ev_ea23ad8a07d6".to_string()),
            request_id: Some("req_abc".to_string()),
            checked_at: "2026-12-24T10:00:00Z".to_string(),
            source_url: LAMBDA_SOURCE_URL.to_string(),
            error: None,
        };
        store.record(&[row.clone()], &[attempt]).await.unwrap();

        let loaded = SnapshotStore::new(&path).load().await;
        assert_eq!(loaded.rows.len(), 1);
        assert_eq!(loaded.rows[0].price_per_hour_usd, 4.59);
        assert_eq!(
            loaded.rows[0].evidence_id.as_deref(),
            Some("ev_ea23ad8a07d6")
        );
        assert_eq!(loaded.attempts.len(), 1);
        assert!(!loaded.updated_at.is_empty());

        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(raw.get("updatedAt").is_some());
        assert!(raw.get("rows").is_some());
        assert!(raw.get("attempts").is_some());

        // Upsert replaces existing provider+variant+billing without duplicating.
        row.price_per_hour_usd = 4.60;
        store.record(&[row], &[]).await.unwrap();
        assert_eq!(store.load().await.rows.len(), 1);
        assert_eq!(store.load().await.rows[0].price_per_hour_usd, 4.60);

        // Corrupt file fails soft to empty snapshot and never panics.
        std::fs::write(&path, "{ this is not valid json").unwrap();
        let corrupt = store.load().await;
        assert!(corrupt.rows.is_empty() && corrupt.attempts.is_empty());

        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn refresh_unconfigured_is_fail_soft_without_network() {
        let dir = temp_dir("unconfigured");
        let store = SnapshotStore::new(dir.join("snapshot.json"));
        let cfg = test_config();
        assert!(!cfg.configured());

        let client = reqwest::Client::new();
        let report = refresh_once(&cfg, &store, &client).await;
        assert!(!report.ok);
        assert_eq!(report.updated_rows, 0);
        assert!(report
            .attempts
            .iter()
            .any(|a| !a.ok && a.error.as_deref() == Some("gateway_not_configured")));

        let persisted = store.load().await;
        assert_eq!(persisted.attempts.len(), 1);
        assert!(persisted.rows.is_empty());

        let status = status_json(&cfg, &store).await;
        assert_eq!(status["configured"], false);
        assert_eq!(status["snapshotFileRows"], 0);
        assert!(status["attempts"].is_array());
        let serialized = serde_json::to_string(&status).unwrap();
        assert!(!serialized.contains("api_key"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn status_json_keeps_latest_attempt_per_provider_and_redacts_secrets() {
        let dir = temp_dir("status");
        let store = SnapshotStore::new(dir.join("snapshot.json"));
        let mut cfg = test_config();
        cfg.api_key = Some("super-secret-key-value".to_string());
        cfg.admin_token = Some("super-secret-admin-value".to_string());

        let mk = |provider: &str, ok: bool, err: Option<&str>| RefreshAttempt {
            provider: provider.to_string(),
            ok,
            evidence_id: None,
            request_id: None,
            checked_at: now_rfc3339(),
            source_url: "https://example.test".to_string(),
            error: err.map(str::to_string),
        };
        store
            .record(
                &[],
                &[
                    mk("Lambda", false, Some("first failure")),
                    mk("Lambda", true, None),
                    mk("Vast.ai", false, Some("second failure")),
                ],
            )
            .await
            .unwrap();

        let status = status_json(&cfg, &store).await;
        let attempts = status["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0]["provider"], "Lambda");
        assert_eq!(attempts[0]["ok"], true);
        assert_eq!(attempts[1]["provider"], "Vast.ai");
        assert_eq!(attempts[1]["ok"], false);

        let serialized = serde_json::to_string(&status).unwrap();
        assert!(!serialized.contains("super-secret-key-value"));
        assert!(!serialized.contains("super-secret-admin-value"));
        let _ = std::fs::remove_dir_all(dir);
    }

    type MockResponses =
        std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, Value>>>;

    async fn spawn_mock_gateway(responses: MockResponses) -> String {
        use axum::extract::State;
        use axum::routing::post;
        use axum::{Json, Router};

        async fn handle(
            State(responses): State<MockResponses>,
            Json(body): Json<Value>,
        ) -> Json<Value> {
            let url = body.get("url").and_then(Value::as_str).unwrap_or("");
            let resp = responses
                .lock()
                .unwrap()
                .get(url)
                .cloned()
                .unwrap_or_else(|| json!({"error": "unmocked url"}));
            Json(resp)
        }

        let app = Router::new()
            .route("/v1/research/fetch", post(handle))
            .with_state(responses);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    fn mock_map(entries: Vec<(&str, Value)>) -> MockResponses {
        std::sync::Arc::new(std::sync::Mutex::new(
            entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ))
    }

    fn lambda_row() -> QuoteRow {
        QuoteRow {
            provider: "Lambda".to_string(),
            gpu: "H100".to_string(),
            variant: "SXM".to_string(),
            billing: "on-demand".to_string(),
            price_per_hour_usd: 4.11,
            source_url: LAMBDA_SOURCE_URL.to_string(),
            checked_at: "2026-12-20T00:00:00Z".to_string(),
            source_type: "gateway-evidence".to_string(),
            source_passage: String::new(),
            source_passage_kind: String::new(),
            evidence_id: Some("ev_prev".to_string()),
            request_id: Some("req_prev".to_string()),
        }
    }

    #[tokio::test]
    async fn refresh_missing_or_non_u64_fetched_at_fails_validation_and_keeps_rows() {
        let fetched_at = 1_798_070_400u64; // 2026-12-24T00:00:00Z
        for bad_body in [
            json!({"markdown": LAMBDA_FIXTURE, "evidence_id": "ev_1"}),
            json!({"markdown": LAMBDA_FIXTURE, "fetched_at": "not-a-u64", "evidence_id": "ev_1"}),
            json!({"markdown": LAMBDA_FIXTURE, "fetched_at": -5, "evidence_id": "ev_1"}),
        ] {
            let dir = temp_dir("fetched-at-invalid");
            let store = SnapshotStore::new(dir.join("snapshot.json"));
            store.record(&[lambda_row()], &[]).await.unwrap();

            let responses = mock_map(vec![
                (LAMBDA_SOURCE_URL, bad_body),
                (
                    VAST_SOURCE_URL,
                    json!({
                        "markdown": ALITEQ_FIXTURE,
                        "fetched_at": fetched_at,
                        "evidence_id": "ev_vast"
                    }),
                ),
            ]);
            let url = spawn_mock_gateway(responses).await;
            let mut cfg = test_config();
            cfg.gateway_url = url;
            cfg.api_key = Some("test-key".to_string());

            let report = refresh_once(&cfg, &store, &reqwest::Client::new()).await;
            assert!(!report.attempts.iter().any(|a| a.provider == "Lambda" && a.ok));
            let lambda_attempt = report
                .attempts
                .iter()
                .find(|a| a.provider == "Lambda")
                .unwrap();
            assert!(!lambda_attempt.ok);
            assert!(lambda_attempt
                .error
                .as_deref()
                .unwrap_or("")
                .contains("gateway response missing fetched_at"));

            let persisted = store.load().await;
            let lambda_rows: Vec<_> = persisted
                .rows
                .iter()
                .filter(|r| r.provider == "Lambda")
                .collect();
            assert_eq!(lambda_rows.len(), 1);
            assert_eq!(lambda_rows[0].price_per_hour_usd, 4.11);
            assert_eq!(lambda_rows[0].checked_at, "2026-12-20T00:00:00Z");

            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn refresh_valid_fetched_at_sets_row_checked_at_and_persists() {
        let fetched_at = 1_798_070_400u64;
        let responses = mock_map(vec![
            (
                LAMBDA_SOURCE_URL,
                json!({"markdown": LAMBDA_FIXTURE, "fetched_at": fetched_at, "evidence_id": "ev_l"}),
            ),
            (
                VAST_SOURCE_URL,
                json!({"markdown": ALITEQ_FIXTURE, "fetched_at": fetched_at, "evidence_id": "ev_v"}),
            ),
        ]);
        let url = spawn_mock_gateway(responses).await;
        let dir = temp_dir("fetched-at-valid");
        let store = SnapshotStore::new(dir.join("snapshot.json"));
        let mut cfg = test_config();
        cfg.gateway_url = url;
        cfg.api_key = Some("test-key".to_string());

        let report = refresh_once(&cfg, &store, &reqwest::Client::new()).await;
        assert!(report.ok);
        assert_eq!(report.updated_rows, 3);
        assert!(report.attempts.iter().all(|a| a.ok));

        let persisted = store.load().await;
        assert!(persisted
            .rows
            .iter()
            .all(|r| r.checked_at == "2026-12-24T00:00:00Z"));

        let find_row = |provider: &str, variant: &str| {
            persisted
                .rows
                .iter()
                .find(|r| r.provider == provider && r.variant == variant)
                .unwrap()
        };
        let lambda = find_row("Lambda", "SXM");
        assert_eq!(lambda.source_passage, LAMBDA_ROW_LINE);
        assert_eq!(lambda.source_passage_kind, "provider-page");
        let vast_sxm = find_row("Vast.ai", "SXM");
        assert_eq!(vast_sxm.source_passage, VAST_SXM_PROSE_LINE);
        assert_eq!(vast_sxm.source_passage_kind, "provider-page");
        let vast_pcie = find_row("Vast.ai", "PCIe");
        assert_eq!(vast_pcie.source_passage, VAST_PCIE_ROW_LINE);
        assert_eq!(vast_pcie.source_passage_kind, "provider-page");

        let comparison = crate::compare::build_comparison(
            "H100",
            24,
            "SXM",
            "on-demand",
            persisted.rows.clone(),
            Vec::new(),
            "2026-12-24T01:00:00Z",
        );
        let assert_passage = |collection: &Value, provider: &str, passage: &str| {
            let item = collection
                .as_array()
                .unwrap()
                .iter()
                .find(|q| q["provider"] == provider)
                .unwrap();
            assert_eq!(item["sourcePassage"], passage);
            assert_eq!(item["sourcePassageKind"], "provider-page");
        };
        assert_passage(&comparison["quotes"], "Lambda", LAMBDA_ROW_LINE);
        assert_passage(&comparison["quotes"], "Vast.ai", VAST_SXM_PROSE_LINE);
        assert_passage(
            &comparison["rejectedQuotes"],
            "Vast.ai",
            VAST_PCIE_ROW_LINE,
        );

        let pcie_comparison = crate::compare::build_comparison(
            "H100",
            24,
            "PCIe",
            "on-demand",
            persisted.rows,
            Vec::new(),
            "2026-12-24T01:00:00Z",
        );
        assert_passage(&pcie_comparison["quotes"], "Vast.ai", VAST_PCIE_ROW_LINE);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn refresh_persistence_failure_reports_not_ok_and_zero_updated_rows() {
        let responses = mock_map(vec![
            (
                LAMBDA_SOURCE_URL,
                json!({"markdown": LAMBDA_FIXTURE, "fetched_at": 1_798_070_400u64, "evidence_id": "ev_l"}),
            ),
            (
                VAST_SOURCE_URL,
                json!({"markdown": ALITEQ_FIXTURE, "fetched_at": 1_798_070_400u64, "evidence_id": "ev_v"}),
            ),
        ]);
        let url = spawn_mock_gateway(responses).await;
        let dir = temp_dir("persist-fail");
        // Make the target snapshot path an existing directory so atomic rename fails.
        let snap_path = dir.join("snapshot.json");
        std::fs::create_dir_all(&snap_path).unwrap();
        let store = SnapshotStore::new(&snap_path);

        let mut cfg = test_config();
        cfg.gateway_url = url;
        cfg.api_key = Some("test-key".to_string());

        let report = refresh_once(&cfg, &store, &reqwest::Client::new()).await;
        assert!(!report.ok);
        assert_eq!(report.updated_rows, 0);
        assert!(report.attempts.iter().all(|a| !a.ok));
        assert!(report
            .attempts
            .iter()
            .all(|a| a.error.as_deref().unwrap_or("").contains("persistence failed")));
        assert!(store.load().await.rows.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }
}
