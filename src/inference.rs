//! Inference passes over a pricing source text:
//! - Pass 1 (extractor): extracts `{provider, gpu, variant, pricePerHourUsd, unit, billing, sourceSpan}`.
//! - Pass 2 (exception transcriber): transcribes `{exceptions: [...]}` verbatim caveats.
//!
//! Two provider setups are supported, both running the same independent passes:
//! - Fortytwo (pass 1) and Z.ai (pass 2), each with its own key.
//! - An OpenAI-compatible provider used for BOTH passes independently
//!   (`INFERENCE_API_KEY`, `INFERENCE_BASE_URL`, `INFERENCE_MODEL`, `INFERENCE_PROVIDER`).
//!
//! Neither pass is a fallback for the other, and pass 2 never sees pass 1 output
//! (its request is built solely from `source_text`). Each pass fails soft into
//! its own `error` status; a missing key yields `pending-approval` with no network call.
//!
//! `accuracy_report` scores a deterministic string-parsing baseline against human
//! labels. That baseline is NOT model accuracy; model metrics stay `null` until
//! real model outputs are scored with `score_predictions` and recorded in
//! `data/model-accuracy.json`.

use std::collections::BTreeSet;
use std::env;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

const FORTYTWO_URL: &str = "https://api.fortytwo.network/v1/chat/completions";
const ZAI_URL: &str = "https://api.z.ai/api/paas/v4/chat/completions";
const ZAI_MODEL: &str = "glm-4.6";
const DEFAULT_FORTYTWO_MODEL: &str = "meta-llama/Llama-3.1-8B-Instruct";
const DEFAULT_INFERENCE_BASE_URL: &str = "https://api.hub.sybil.com/v1";
const DEFAULT_INFERENCE_MODEL: &str = "deepseek-ai/DeepSeek-V4.1-Flash-1214";
const DEFAULT_INFERENCE_PROVIDER: &str = "sybil";
const PASS_TIMEOUT_SECS: u64 = 8;
const INFERENCE_TIMEOUT_SECS: u64 = 30;

const LABELS_JSON: &str = include_str!("../data/labels.json");
const MODEL_ACCURACY_JSON: &str = include_str!("../data/model-accuracy.json");
const PRICE_TOLERANCE: f64 = 0.005;
const EXTRACTOR_FIELDS: [&str; 7] = [
    "provider",
    "gpu",
    "variant",
    "pricePerHourUsd",
    "unit",
    "billing",
    "sourceSpan",
];

const FORTYTWO_SYSTEM_PROMPT: &str = "Extract a single GPU pricing record from the user pricing text. Reply with JSON only, no prose: {\"provider\": string, \"gpu\": string, \"variant\": string, \"pricePerHourUsd\": number, \"unit\": string, \"billing\": string, \"sourceSpan\": string}. Rules: provider is every word before the GPU name exactly as written (for example a two-word provider stays two words). variant is the word right after the GPU name. billing is the word(s) between variant and the price. unit is the exact unit phrase after the price including the word per (for example per GPU-hour). sourceSpan is exactly the dollar price plus the unit phrase and nothing else (for example $4.39 per GPU-hour), an exact verbatim substring. Never invent values.";

const ZAI_SYSTEM_PROMPT: &str = "List the caveat or exception phrases in the user pricing text. Reply with JSON only, no prose: {\"exceptions\": [string]}. Caveats appear after a semicolon, separated by commas: return each comma-separated phrase trimmed, exactly as written, one array item per phrase. If there is no semicolon caveat section, return an empty array.";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelDataset {
    pub name: String,
    pub labeled_by: String,
    pub source: String,
    pub note: String,
    pub cases: Vec<LabelCase>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelCase {
    pub id: String,
    pub source_text: String,
    pub label: Label,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub provider: String,
    pub gpu: String,
    pub variant: String,
    pub price_per_hour_usd: f64,
    pub unit: String,
    pub billing: String,
    pub source_span: String,
    pub exceptions: Vec<String>,
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Pre-call lifecycle status for a pass given its key presence (pure seam).
pub fn status_for_key(key: Option<&str>) -> &'static str {
    match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(_) => "configured",
        None => "pending-approval",
    }
}

fn fortytwo_model() -> String {
    non_empty_env("FORTYTWO_MODEL").unwrap_or_else(|| DEFAULT_FORTYTWO_MODEL.to_string())
}

#[derive(Debug, Clone)]
pub struct InferenceConfig {
    pub provider: String,
    pub base_url: String,
    pub model: String,
}

impl InferenceConfig {
    fn from_env() -> Self {
        Self {
            provider: non_empty_env("INFERENCE_PROVIDER")
                .unwrap_or_else(|| DEFAULT_INFERENCE_PROVIDER.to_string()),
            base_url: non_empty_env("INFERENCE_BASE_URL")
                .unwrap_or_else(|| DEFAULT_INFERENCE_BASE_URL.to_string()),
            model: non_empty_env("INFERENCE_MODEL")
                .unwrap_or_else(|| DEFAULT_INFERENCE_MODEL.to_string()),
        }
    }

    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }
}

/// Public `/status` fragment describing the independent passes.
pub fn status_json() -> Value {
    status_json_with_keys_and_inference(
        non_empty_env("FORTYTWO_API_KEY").as_deref(),
        non_empty_env("ZAI_API_KEY").as_deref(),
        non_empty_env("INFERENCE_API_KEY").as_deref(),
    )
}

#[allow(dead_code)]
pub fn status_json_with_keys(fortytwo_key: Option<&str>, zai_key: Option<&str>) -> Value {
    status_json_with_keys_and_inference(fortytwo_key, zai_key, None)
}

pub fn status_json_with_keys_and_inference(
    fortytwo_key: Option<&str>,
    zai_key: Option<&str>,
    inference_key: Option<&str>,
) -> Value {
    json!({
        "mode": "two-independent-passes",
        "fallback": false,
        "passes": {
            "fortytwo": {
                "role": "extractor",
                "env": "FORTYTWO_API_KEY",
                "modelEnv": "FORTYTWO_MODEL",
                "defaultModel": DEFAULT_FORTYTWO_MODEL,
                "status": status_for_key(fortytwo_key),
            },
            "zai": {
                "role": "exception-transcriber",
                "env": "ZAI_API_KEY",
                "model": ZAI_MODEL,
                "status": status_for_key(zai_key),
            },
            "inference": {
                "role": "extractor+exception-transcriber",
                "env": "INFERENCE_API_KEY",
                "baseUrlEnv": "INFERENCE_BASE_URL",
                "modelEnv": "INFERENCE_MODEL",
                "defaultModel": DEFAULT_INFERENCE_MODEL,
                "status": status_for_key(inference_key),
            },
        },
        "accuracyEndpoint": "/api/accuracy",
    })
}

fn chat_request_body(model: &str, system_prompt: &str, source_text: &str) -> Value {
    json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": source_text },
        ],
        "temperature": 0.0,
        "max_tokens": 600,
        "stream": false,
    })
}

fn fortytwo_request_body(model: &str, source_text: &str) -> Value {
    chat_request_body(model, FORTYTWO_SYSTEM_PROMPT, source_text)
}

/// Pass 2 request body: user message is the source text ONLY, and the system
/// prompt never mentions any pass-1 field.
fn zai_request_body(source_text: &str) -> Value {
    chat_request_body(ZAI_MODEL, ZAI_SYSTEM_PROMPT, source_text)
}

fn extract_content(body: &Value) -> Option<&str> {
    let content = body
        .get("choices")?
        .as_array()?
        .first()?
        .get("message")?
        .get("content")?
        .as_str()?
        .trim();
    if content.is_empty() {
        None
    } else {
        Some(content)
    }
}

async fn post_chat(
    url: &str,
    api_key: &str,
    request: &Value,
    timeout_secs: u64,
) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| "failed to build HTTP client".to_string())?;

    let response = client
        .post(url)
        .bearer_auth(api_key)
        .json(request)
        .send()
        .await
        .map_err(|_| "chat request failed".to_string())?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("chat endpoint returned HTTP {status}"));
    }

    response
        .json::<Value>()
        .await
        .map_err(|_| "chat endpoint returned invalid JSON".to_string())
}

fn required_non_empty_str<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("field '{field}' must be a non-empty string"))
}

/// Validates a pass-1 extraction without repairing any field.
pub fn validate_extraction(value: &Value, source_text: &str) -> Result<(), String> {
    if !value.is_object() {
        return Err("extraction must be a JSON object".to_string());
    }
    for field in ["provider", "gpu", "variant", "unit", "billing"] {
        required_non_empty_str(value, field)?;
    }
    value
        .get("pricePerHourUsd")
        .and_then(Value::as_f64)
        .filter(|p| p.is_finite() && *p > 0.0)
        .ok_or_else(|| "field 'pricePerHourUsd' must be a finite number > 0".to_string())?;
    // Compare the original, untrimmed span: a span padded with whitespace
    // that is absent from the source text is not a verbatim substring.
    required_non_empty_str(value, "sourceSpan")?;
    let span = value.get("sourceSpan").and_then(Value::as_str).unwrap_or("");
    if !source_text.contains(span) {
        return Err("field 'sourceSpan' is not a verbatim substring of source text".to_string());
    }
    Ok(())
}

/// Validates pass-2 exceptions and returns the verified verbatim phrases.
pub fn validate_exceptions(value: &Value, source_text: &str) -> Result<Vec<String>, String> {
    let items = value
        .get("exceptions")
        .and_then(Value::as_array)
        .ok_or_else(|| "field 'exceptions' must be an array of strings".to_string())?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let phrase = item
            .as_str()
            .filter(|s| !s.is_empty() && source_text.contains(s))
            .ok_or_else(|| {
                "each exception must be a non-empty verbatim substring of source text".to_string()
            })?;
        out.push(phrase.to_owned());
    }
    Ok(out)
}

async fn run_fortytwo_pass(source_text: &str, api_key: Option<String>) -> Value {
    let Some(key) = api_key else {
        return json!({
            "provider": "fortytwo",
            "role": "extractor",
            "status": "pending-approval",
            "output": null,
            "error": null,
        });
    };
    let request = fortytwo_request_body(&fortytwo_model(), source_text);
    let result = fetch_fortytwo_extraction(&key, &request, source_text).await;
    match result {
        Ok(value) => json!({
            "provider": "fortytwo",
            "role": "extractor",
            "status": "ok",
            "output": value,
            "error": null,
        }),
        Err(message) => json!({
            "provider": "fortytwo",
            "role": "extractor",
            "status": "error",
            "output": null,
            "error": message,
        }),
    }
}

async fn fetch_fortytwo_extraction(
    key: &str,
    request: &Value,
    source_text: &str,
) -> Result<Value, String> {
    fetch_extraction(FORTYTWO_URL, key, request, source_text, PASS_TIMEOUT_SECS).await
}

async fn fetch_extraction(
    url: &str,
    key: &str,
    request: &Value,
    source_text: &str,
    timeout_secs: u64,
) -> Result<Value, String> {
    let body = post_chat(url, key, request, timeout_secs).await?;
    let content =
        extract_content(&body).ok_or_else(|| "extractor response missing content".to_string())?;
    let value: Value = serde_json::from_str(content)
        .map_err(|_| "extractor response content was not valid JSON".to_string())?;
    validate_extraction(&value, source_text)?;
    Ok(value)
}

async fn run_zai_pass(source_text: &str, api_key: Option<String>) -> Value {
    let Some(key) = api_key else {
        return json!({
            "provider": "zai",
            "role": "exception-transcriber",
            "status": "pending-approval",
            "output": null,
            "error": null,
        });
    };
    let request = zai_request_body(source_text);
    let result = fetch_zai_exceptions(&key, &request, source_text).await;
    match result {
        Ok(exceptions) => json!({
            "provider": "zai",
            "role": "exception-transcriber",
            "status": "ok",
            "output": { "exceptions": exceptions },
            "error": null,
        }),
        Err(message) => json!({
            "provider": "zai",
            "role": "exception-transcriber",
            "status": "error",
            "output": null,
            "error": message,
        }),
    }
}

async fn fetch_zai_exceptions(
    key: &str,
    request: &Value,
    source_text: &str,
) -> Result<Vec<String>, String> {
    fetch_exceptions(ZAI_URL, key, request, source_text, PASS_TIMEOUT_SECS).await
}

async fn fetch_exceptions(
    url: &str,
    key: &str,
    request: &Value,
    source_text: &str,
    timeout_secs: u64,
) -> Result<Vec<String>, String> {
    let body = post_chat(url, key, request, timeout_secs).await?;
    let content = extract_content(&body)
        .ok_or_else(|| "exception transcriber response missing content".to_string())?;
    let value: Value = serde_json::from_str(content)
        .map_err(|_| "exception transcriber response content was not valid JSON".to_string())?;
    validate_exceptions(&value, source_text)
}

async fn run_inference_extractor_pass(
    source_text: &str,
    api_key: Option<String>,
    config: &InferenceConfig,
) -> Value {
    let Some(key) = api_key else {
        return json!({
            "provider": config.provider,
            "role": "extractor",
            "status": "pending-approval",
            "output": null,
            "error": null,
        });
    };
    let request = chat_request_body(&config.model, FORTYTWO_SYSTEM_PROMPT, source_text);
    let result = fetch_extraction(
        &config.chat_url(),
        &key,
        &request,
        source_text,
        INFERENCE_TIMEOUT_SECS,
    )
    .await;
    match result {
        Ok(value) => json!({
            "provider": config.provider,
            "role": "extractor",
            "status": "ok",
            "output": value,
            "error": null,
        }),
        Err(message) => json!({
            "provider": config.provider,
            "role": "extractor",
            "status": "error",
            "output": null,
            "error": message,
        }),
    }
}

async fn run_inference_exception_pass(
    source_text: &str,
    api_key: Option<String>,
    config: &InferenceConfig,
) -> Value {
    let Some(key) = api_key else {
        return json!({
            "provider": config.provider,
            "role": "exception-transcriber",
            "status": "pending-approval",
            "output": null,
            "error": null,
        });
    };
    // Pass 2 request is built solely from the original source text.
    let request = chat_request_body(&config.model, ZAI_SYSTEM_PROMPT, source_text);
    let result = fetch_exceptions(
        &config.chat_url(),
        &key,
        &request,
        source_text,
        INFERENCE_TIMEOUT_SECS,
    )
    .await;
    match result {
        Ok(exceptions) => json!({
            "provider": config.provider,
            "role": "exception-transcriber",
            "status": "ok",
            "output": { "exceptions": exceptions },
            "error": null,
        }),
        Err(message) => json!({
            "provider": config.provider,
            "role": "exception-transcriber",
            "status": "error",
            "output": null,
            "error": message,
        }),
    }
}

/// Runs both passes independently and concurrently and returns them side by side.
/// With no keys, every pass reports `pending-approval` and no network call is made.
/// Public programmatic entry point; not yet wired to an HTTP route.
#[allow(dead_code)]
pub async fn run_inference(source_text: &str) -> Value {
    run_inference_with_inference_key(
        source_text,
        non_empty_env("FORTYTWO_API_KEY"),
        non_empty_env("ZAI_API_KEY"),
        non_empty_env("INFERENCE_API_KEY"),
    )
    .await
}

/// Status-injection seam so tests never read or mutate process environment keys.
#[allow(dead_code)]
pub async fn run_inference_with_keys(
    source_text: &str,
    fortytwo_key: Option<String>,
    zai_key: Option<String>,
) -> Value {
    run_inference_with_inference_key(source_text, fortytwo_key, zai_key, None).await
}

/// Injection seam including the OpenAI-compatible inference provider key.
pub async fn run_inference_with_inference_key(
    source_text: &str,
    fortytwo_key: Option<String>,
    zai_key: Option<String>,
    inference_key: Option<String>,
) -> Value {
    let config = InferenceConfig::from_env();
    run_inference_with_config(source_text, fortytwo_key, zai_key, inference_key, &config).await
}

/// Injection seam for the inference provider config (provider, base URL, model).
pub async fn run_inference_with_config(
    source_text: &str,
    fortytwo_key: Option<String>,
    zai_key: Option<String>,
    inference_key: Option<String>,
    config: &InferenceConfig,
) -> Value {
    let (fortytwo, zai, (extractor, exception_transcriber)) = tokio::join!(
        run_fortytwo_pass(source_text, fortytwo_key),
        run_zai_pass(source_text, zai_key),
        async {
            let (extractor, exception_transcriber) = tokio::join!(
                run_inference_extractor_pass(source_text, inference_key.clone(), config),
                run_inference_exception_pass(source_text, inference_key, config),
            );
            (extractor, exception_transcriber)
        },
    );
    json!({
        "fortytwo": fortytwo,
        "zai": zai,
        "inference": {
            "provider": config.provider,
            "model": config.model,
            "extractor": extractor,
            "exceptionTranscriber": exception_transcriber,
        },
    })
}

/// Deterministic string-parsing baseline extractor (NO LLM, no network).
/// Parses lines shaped like `<provider> H100 <variant> <billing> $<price> per GPU-hour[; caveats]`.
pub fn baseline_extract(source_text: &str) -> Result<Value, String> {
    let head = source_text.split(';').next().unwrap_or(source_text).trim();
    let dollar_idx = head
        .find('$')
        .ok_or_else(|| "pricing line missing '$' price marker".to_string())?;
    let before_price = head[..dollar_idx].trim();
    let tokens: Vec<&str> = before_price.split_whitespace().collect();
    let gpu_idx = tokens
        .iter()
        .position(|t| *t == "H100")
        .ok_or_else(|| "pricing line missing H100 GPU token".to_string())?;
    if gpu_idx == 0 || tokens.len() < gpu_idx + 3 {
        return Err("pricing line missing provider, variant, or billing tokens".to_string());
    }

    let after_dollar = &head[dollar_idx + 1..];
    let price_token = after_dollar
        .split_whitespace()
        .next()
        .ok_or_else(|| "pricing line missing price number".to_string())?;
    let price: f64 = price_token
        .parse()
        .map_err(|_| "price token is not a number".to_string())?;

    const UNIT: &str = "per GPU-hour";
    let unit_rel = head[dollar_idx..]
        .find(UNIT)
        .ok_or_else(|| "pricing line missing unit phrase".to_string())?;
    let span_end = dollar_idx + unit_rel + UNIT.len();
    let source_span = &head[dollar_idx..span_end];

    let value = json!({
        "provider": tokens[..gpu_idx].join(" "),
        "gpu": tokens[gpu_idx],
        "variant": tokens[gpu_idx + 1],
        "pricePerHourUsd": price,
        "unit": UNIT,
        "billing": tokens[gpu_idx + 2..].join(" "),
        "sourceSpan": source_span,
    });
    validate_extraction(&value, source_text)?;
    Ok(value)
}

/// Deterministic baseline exception transcriber: splits the post-`;` caveat
/// section on commas into verbatim phrases (no LLM, no network).
pub fn baseline_exceptions(source_text: &str) -> Vec<String> {
    match source_text.split_once(';') {
        Some((_, tail)) => tail
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        None => Vec::new(),
    }
}

fn baseline_predictions(labels: &[LabelCase]) -> Vec<Value> {
    labels
        .iter()
        .map(|case| {
            let mut map = match baseline_extract(&case.source_text) {
                Ok(Value::Object(map)) => map,
                _ => Map::new(),
            };
            map.insert(
                "exceptions".to_string(),
                json!(baseline_exceptions(&case.source_text)),
            );
            Value::Object(map)
        })
        .collect()
}

fn rounded_ratio(num: usize, den: usize) -> f64 {
    if den == 0 {
        return 0.0;
    }
    ((num as f64 / den as f64) * 10_000.0).round() / 10_000.0
}

fn field_matches(field: &str, pred: &Value, label: &Label) -> bool {
    match field {
        "provider" => pred.get(field).and_then(Value::as_str) == Some(label.provider.as_str()),
        "gpu" => pred.get(field).and_then(Value::as_str) == Some(label.gpu.as_str()),
        "variant" => pred.get(field).and_then(Value::as_str) == Some(label.variant.as_str()),
        "pricePerHourUsd" => pred
            .get(field)
            .and_then(Value::as_f64)
            .is_some_and(|p| p.is_finite() && (p - label.price_per_hour_usd).abs() <= PRICE_TOLERANCE),
        "unit" => pred.get(field).and_then(Value::as_str) == Some(label.unit.as_str()),
        "billing" => pred.get(field).and_then(Value::as_str) == Some(label.billing.as_str()),
        "sourceSpan" => {
            pred.get(field).and_then(Value::as_str) == Some(label.source_span.as_str())
        }
        _ => false,
    }
}

/// Scores predictions against labels. `predictions[i]` is a JSON object with the
/// seven extractor fields and an `exceptions` string array (for two-pass model
/// outputs, merge pass 1 `output` with pass 2's `exceptions`). Missing or
/// malformed entries simply fail the affected fields; no panics, no network.
pub fn score_predictions(predictions: &[Value], labels: &[LabelCase]) -> Value {
    let case_count = labels.len();
    let mut field_hits = [0usize; EXTRACTOR_FIELDS.len()];
    let mut case_exact_hits = 0usize;
    let mut exception_tp = 0usize;
    let mut pred_exception_total = 0usize;
    let mut label_exception_total = 0usize;

    for (i, case) in labels.iter().enumerate() {
        let empty = Value::Null;
        let pred = predictions.get(i).unwrap_or(&empty);
        let mut case_exact = true;
        for (f_idx, field) in EXTRACTOR_FIELDS.iter().enumerate() {
            if field_matches(field, pred, &case.label) {
                field_hits[f_idx] += 1;
            } else {
                case_exact = false;
            }
        }
        if case_exact {
            case_exact_hits += 1;
        }

        let pred_set: BTreeSet<&str> = pred
            .get("exceptions")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let label_set: BTreeSet<&str> =
            case.label.exceptions.iter().map(String::as_str).collect();
        exception_tp += pred_set.intersection(&label_set).count();
        pred_exception_total += pred_set.len();
        label_exception_total += label_set.len();
    }

    let mut per_field = Map::new();
    for (f_idx, field) in EXTRACTOR_FIELDS.iter().enumerate() {
        per_field.insert(
            (*field).to_string(),
            json!(rounded_ratio(field_hits[f_idx], case_count)),
        );
    }
    let total_hits: usize = field_hits.iter().sum();
    let precision = rounded_ratio(exception_tp, pred_exception_total);
    let recall = rounded_ratio(exception_tp, label_exception_total);
    let f1 = if precision + recall == 0.0 {
        0.0
    } else {
        ((2.0 * precision * recall / (precision + recall)) * 10_000.0).round() / 10_000.0
    };

    json!({
        "caseCount": case_count,
        "perField": Value::Object(per_field),
        "overallFieldAccuracy": rounded_ratio(total_hits, case_count * EXTRACTOR_FIELDS.len()),
        "caseExactMatchRate": rounded_ratio(case_exact_hits, case_count),
        "exceptions": { "precision": precision, "recall": recall, "f1": f1 },
    })
}

fn load_labels() -> LabelDataset {
    serde_json::from_str(LABELS_JSON).expect("embedded data/labels.json must parse")
}

/// Parses embedded model-accuracy measurements (pure seam, no I/O).
/// Only a `"measured"` file with a numeric `metrics.overallFieldAccuracy` and
/// non-empty model/provider/measuredAtUtc/dataset plus caseCount exposes
/// `modelAccuracy` as the full metrics object; anything else stays `null`
/// with an honest reason.
pub fn parse_model_accuracy(raw: &str) -> Value {
    let not_measured = |reason: &str, doc: Option<&Value>| {
        json!({
            "status": "not-measured",
            "modelAccuracy": Value::Null,
            "measuredAtUtc": Value::Null,
            "model": Value::Null,
            "provider": Value::Null,
            "dataset": doc.and_then(|d| d.get("dataset")).cloned().unwrap_or(Value::Null),
            "caseCount": doc.and_then(|d| d.get("caseCount")).cloned().unwrap_or(json!(0)),
            "reason": reason,
        })
    };

    let doc: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(_) => {
            return not_measured(
                "embedded model-accuracy.json is invalid JSON; model accuracy not measured",
                None,
            )
        }
    };

    let non_empty = |field: &str| {
        doc.get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let measured = doc.get("status").and_then(Value::as_str) == Some("measured");
    let metrics = doc.get("metrics").filter(|m| m.is_object());
    let overall = metrics
        .and_then(|m| m.get("overallFieldAccuracy"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite());
    let case_count = doc.get("caseCount").and_then(Value::as_u64);
    let model = non_empty("model");
    let provider = non_empty("provider");
    let measured_at = non_empty("measuredAtUtc");
    let dataset = non_empty("dataset");

    match (measured, metrics, overall, case_count, model, provider, measured_at, dataset) {
        (true, Some(metrics), Some(_), Some(case_count), Some(model), Some(provider), Some(measured_at), Some(dataset)) => {
            json!({
                "status": "measured",
                "modelAccuracy": metrics.clone(),
                "measuredAtUtc": measured_at,
                "model": model,
                "provider": provider,
                "dataset": dataset,
                "caseCount": case_count,
                "reason": Value::Null,
            })
        }
        _ if !measured => not_measured(
            "inference provider accuracy not measured yet (data/model-accuracy.json status is not-measured)",
            Some(&doc),
        ),
        _ => not_measured(
            "data/model-accuracy.json is missing required measured fields; model accuracy not measured",
            Some(&doc),
        ),
    }
}

pub fn accuracy_report() -> Value {
    accuracy_report_with_keys(
        non_empty_env("FORTYTWO_API_KEY").as_deref(),
        non_empty_env("ZAI_API_KEY").as_deref(),
    )
}

pub fn accuracy_report_with_keys(
    fortytwo_key: Option<&str>,
    zai_key: Option<&str>,
) -> Value {
    let dataset = load_labels();
    let baseline_metrics = score_predictions(&baseline_predictions(&dataset.cases), &dataset.cases);

    let model_entry = |key: Option<&str>| {
        let status = status_for_key(key);
        let reason = if status == "pending-approval" {
            "no API key yet; model accuracy not measured"
        } else {
            "API key configured; model accuracy not measured yet (no model outputs scored)"
        };
        json!({
            "status": status,
            "modelAccuracy": Value::Null,
            "reason": reason,
        })
    };

    json!({
        "dataset": {
            "name": dataset.name,
            "labeledBy": dataset.labeled_by,
            "source": dataset.source,
            "note": dataset.note,
            "caseCount": dataset.cases.len(),
        },
        "baseline": {
            "method": "deterministic string parser (no LLM, no network)",
            "isModelAccuracy": false,
            "note": "Deterministic baseline over human-transcribed template lines; NOT Fortytwo or Z.ai model accuracy.",
            "metrics": baseline_metrics,
        },
        "model": {
            "fortytwo": model_entry(fortytwo_key),
            "zai": model_entry(zai_key),
            "inference": parse_model_accuracy(MODEL_ACCURACY_JSON),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VAST_SOURCE: &str = "Vast.ai H100 SXM on-demand $2.21 per GPU-hour; marketplace median, listings from $1.73/h depending on host, typical rate varies by host";

    #[test]
    fn labels_dataset_parses_and_matches_snapshot_and_substrings() {
        let dataset = load_labels();
        assert_eq!(dataset.labeled_by, "human");
        assert_eq!(
            dataset.source,
            "transcribed from curated snapshot data/quotes.json checked 2026-12-24"
        );
        assert_eq!(dataset.cases.len(), 8);
        assert!(dataset.note.contains("not live scrapes"));

        let quotes: Value =
            serde_json::from_str(include_str!("../data/quotes.json")).unwrap();
        let rows = quotes["quotes"].as_array().unwrap();

        for case in &dataset.cases {
            let label = &case.label;
            assert!(case.source_text.contains(&label.source_span));
            assert!(!label.source_span.is_empty());
            for exception in &label.exceptions {
                assert!(
                    case.source_text.contains(exception),
                    "exception '{exception}' must be verbatim substring"
                );
            }
            assert!(rows.iter().any(|row| {
                row["provider"] == label.provider
                    && row["gpu"] == label.gpu
                    && row["variant"] == label.variant
                    && row["billing"] == label.billing
                    && (row["pricePerHourUsd"].as_f64().unwrap() - label.price_per_hour_usd).abs()
                        < 1e-9
            }));
        }
    }

    #[test]
    fn baseline_parser_extracts_expected_fields_and_exceptions() {
        let extracted = baseline_extract(VAST_SOURCE).unwrap();
        validate_extraction(&extracted, VAST_SOURCE).unwrap();
        assert_eq!(extracted["provider"], "Vast.ai");
        assert_eq!(extracted["variant"], "SXM");
        assert_eq!(extracted["pricePerHourUsd"], 2.21);
        assert_eq!(extracted["sourceSpan"], "$2.21 per GPU-hour");
        assert_eq!(
            baseline_exceptions(VAST_SOURCE),
            vec![
                "marketplace median",
                "listings from $1.73/h depending on host",
                "typical rate varies by host"
            ]
        );
        assert!(baseline_exceptions("Lambda H100 SXM on-demand $4.89 per GPU-hour").is_empty());
        assert!(baseline_extract("garbage text without a price").is_err());
    }

    #[test]
    fn baseline_metrics_are_computed_live_and_model_numbers_stay_null() {
        let report = accuracy_report_with_keys(None, None);
        let metrics = &report["baseline"]["metrics"];
        assert_eq!(metrics["caseCount"], 8);
        for field in EXTRACTOR_FIELDS {
            assert_eq!(metrics["perField"][field], 1.0, "field {field}");
        }
        assert_eq!(metrics["overallFieldAccuracy"], 1.0);
        assert_eq!(metrics["caseExactMatchRate"], 1.0);
        assert_eq!(metrics["exceptions"]["precision"], 1.0);
        assert_eq!(metrics["exceptions"]["recall"], 1.0);
        assert_eq!(metrics["exceptions"]["f1"], 1.0);
        assert_eq!(report["baseline"]["isModelAccuracy"], false);

        for provider in ["fortytwo", "zai"] {
            assert_eq!(report["model"][provider]["status"], "pending-approval");
            assert!(report["model"][provider]["modelAccuracy"].is_null());
            assert_eq!(
                report["model"][provider]["reason"],
                "no API key yet; model accuracy not measured"
            );
        }
        let inference = &report["model"]["inference"];
        assert!(inference["status"] == "not-measured" || inference["status"] == "measured");
        if inference["status"] == "measured" { assert!(inference["modelAccuracy"]["overallFieldAccuracy"].is_number()); }
        if inference["status"] == "not-measured" { assert!(inference["modelAccuracy"].is_null()); }

        let configured = accuracy_report_with_keys(Some("key-present"), None);
        assert_eq!(configured["model"]["fortytwo"]["status"], "configured");
        assert!(configured["model"]["fortytwo"]["modelAccuracy"].is_null());
        assert_eq!(configured["model"]["zai"]["status"], "pending-approval");
    }

    #[test]
    fn parse_model_accuracy_exposes_measured_metrics_or_stays_null() {
        let measured = json!({
            "status": "measured",
            "provider": "sybil",
            "model": "deepseek-ai/DeepSeek-V4.1-Flash-1214",
            "measuredAtUtc": "2026-12-24T12:00:00Z",
            "dataset": "rackcite-h100-curated-pricing-lines-v1",
            "caseCount": 8,
            "metrics": {
                "caseCount": 8,
                "overallFieldAccuracy": 0.9643,
                "exceptions": { "precision": 0.9, "recall": 0.8, "f1": 0.8471 }
            },
            "usage": { "promptTokens": 100, "completionTokens": 50, "calls": 16 }
        });
        let entry = parse_model_accuracy(&measured.to_string());
        assert_eq!(entry["status"], "measured");
        assert_eq!(entry["modelAccuracy"], measured["metrics"]);
        assert!(entry["modelAccuracy"].is_object());
        assert_eq!(entry["modelAccuracy"]["overallFieldAccuracy"], 0.9643);
        assert_eq!(entry["measuredAtUtc"], "2026-12-24T12:00:00Z");
        assert_eq!(entry["model"], "deepseek-ai/DeepSeek-V4.1-Flash-1214");
        assert_eq!(entry["provider"], "sybil");
        assert_eq!(entry["dataset"], "rackcite-h100-curated-pricing-lines-v1");
        assert_eq!(entry["caseCount"], 8);
        assert!(entry["reason"].is_null());

        let not_measured = parse_model_accuracy(
            &json!({ "status": "not-measured", "modelAccuracy": null }).to_string(),
        );
        assert_eq!(not_measured["status"], "not-measured");
        assert!(not_measured["modelAccuracy"].is_null());

        // status says measured but overallFieldAccuracy is not numeric -> stays null
        let mut invalid = measured.clone();
        invalid["metrics"]["overallFieldAccuracy"] = json!("high");
        let invalid_entry = parse_model_accuracy(&invalid.to_string());
        assert_eq!(invalid_entry["status"], "not-measured");
        assert!(invalid_entry["modelAccuracy"].is_null());
        assert!(invalid_entry["reason"]
            .as_str()
            .unwrap()
            .contains("missing required measured fields"));

        let malformed = parse_model_accuracy("{not json");
        assert!(malformed["modelAccuracy"].is_null());
        assert!(malformed["reason"]
            .as_str()
            .unwrap()
            .contains("invalid JSON"));
    }

    #[test]
    fn scoring_penalizes_wrong_fields_and_exceptions() {
        let dataset = load_labels();
        let mut preds = baseline_predictions(&dataset.cases);
        preds[0]["pricePerHourUsd"] = json!(9.99);
        preds[1]["variant"] = json!("PCIe");
        preds[2]["exceptions"] = json!(["invented caveat"]);

        let metrics = score_predictions(&preds, &dataset.cases);
        assert_eq!(metrics["perField"]["pricePerHourUsd"], 0.875);
        assert_eq!(metrics["perField"]["variant"], 0.875);
        assert_eq!(metrics["perField"]["provider"], 1.0);
        assert_eq!(metrics["overallFieldAccuracy"], 0.9643);
        assert_eq!(metrics["caseExactMatchRate"], 0.75);
        assert_eq!(metrics["exceptions"]["recall"], 0.4);
        assert_eq!(metrics["exceptions"]["precision"], 0.6667);
        assert_eq!(metrics["exceptions"]["f1"], 0.5);

        // Price tolerance: 0.004 off still matches, 0.006 off does not.
        let mut tol = baseline_predictions(&dataset.cases);
        tol[0]["pricePerHourUsd"] = json!(4.39 + 0.004);
        assert_eq!(
            score_predictions(&tol, &dataset.cases)["perField"]["pricePerHourUsd"],
            1.0
        );
        tol[0]["pricePerHourUsd"] = json!(4.39 + 0.006);
        assert_eq!(
            score_predictions(&tol, &dataset.cases)["perField"]["pricePerHourUsd"],
            0.875
        );
    }

    #[test]
    fn validation_rejects_non_substring_spans_and_bad_values() {
        let valid = baseline_extract(VAST_SOURCE).unwrap();
        assert!(validate_extraction(&valid, VAST_SOURCE).is_ok());

        let mut bad_span = valid.clone();
        bad_span["sourceSpan"] = json!("$9.99 per GPU-hour");
        assert!(validate_extraction(&bad_span, VAST_SOURCE).is_err());

        let mut padded_span = valid.clone();
        padded_span["sourceSpan"] = json!("$2.21 per GPU-hour\n");
        assert!(validate_extraction(&padded_span, VAST_SOURCE).is_err());

        let mut empty_span = valid.clone();
        empty_span["sourceSpan"] = json!("");
        assert!(validate_extraction(&empty_span, VAST_SOURCE).is_err());

        for bad_price in [json!(0), json!(-1.5), json!("2.21"), Value::Null] {
            let mut v = valid.clone();
            v["pricePerHourUsd"] = bad_price;
            assert!(validate_extraction(&v, VAST_SOURCE).is_err());
        }

        for field in ["unit", "billing", "provider", "gpu", "variant"] {
            let mut v = valid.clone();
            v[field] = json!("  ");
            assert!(validate_extraction(&v, VAST_SOURCE).is_err(), "{field}");
        }

        let bad_exc = json!({ "exceptions": ["marketplace median", "not in source"] });
        assert!(validate_exceptions(&bad_exc, VAST_SOURCE).is_err());
        let ok_exc = json!({ "exceptions": ["marketplace median"] });
        assert_eq!(
            validate_exceptions(&ok_exc, VAST_SOURCE).unwrap(),
            vec!["marketplace median"]
        );
        assert!(validate_exceptions(&json!({}), VAST_SOURCE).is_err());
    }

    #[test]
    fn pass_two_request_body_contains_source_only_and_no_pass_one_fields() {
        let body = zai_request_body(VAST_SOURCE);
        assert_eq!(body["model"], "glm-4.6");
        assert_eq!(body["stream"], false);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], VAST_SOURCE);
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);

        let system = body["messages"][0]["content"].as_str().unwrap();
        let serialized = body.to_string();
        for pass_one_field in EXTRACTOR_FIELDS {
            assert!(!system.contains(pass_one_field), "system leaked {pass_one_field}");
            assert!(!serialized.contains(pass_one_field), "body leaked {pass_one_field}");
        }

        let p1 = fortytwo_request_body(DEFAULT_FORTYTWO_MODEL, VAST_SOURCE);
        assert_eq!(p1["messages"][1]["content"], VAST_SOURCE);
        assert!(p1["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("sourceSpan"));
    }

    #[tokio::test]
    async fn run_inference_without_keys_returns_pending_approval() {
        // Explicit None keys + default config via injection seam: never touches env or network.
        let config = InferenceConfig {
            provider: DEFAULT_INFERENCE_PROVIDER.to_string(),
            base_url: DEFAULT_INFERENCE_BASE_URL.to_string(),
            model: DEFAULT_INFERENCE_MODEL.to_string(),
        };
        let result =
            run_inference_with_config(VAST_SOURCE, None, None, None, &config).await;
        assert_eq!(result["fortytwo"]["status"], "pending-approval");
        assert_eq!(result["zai"]["status"], "pending-approval");
        assert!(result["fortytwo"]["output"].is_null());
        assert!(result["zai"]["output"].is_null());
        assert!(result["fortytwo"]["error"].is_null());
        assert!(result["zai"]["error"].is_null());
        // Inference provider is included and also pending without a key.
        assert_eq!(result["inference"]["provider"], DEFAULT_INFERENCE_PROVIDER);
        assert_eq!(result["inference"]["model"], DEFAULT_INFERENCE_MODEL);
        assert_eq!(
            result["inference"]["extractor"]["status"],
            "pending-approval"
        );
        assert_eq!(
            result["inference"]["exceptionTranscriber"]["status"],
            "pending-approval"
        );
        assert!(result["inference"]["extractor"]["output"].is_null());
        assert!(result["inference"]["exceptionTranscriber"]["output"].is_null());
        assert_eq!(
            result["inference"]["extractor"]["role"],
            "extractor"
        );
        assert_eq!(
            result["inference"]["exceptionTranscriber"]["role"],
            "exception-transcriber"
        );
    }

    #[tokio::test]
    async fn run_inference_with_inference_key_pending_when_key_none() {
        let config = InferenceConfig {
            provider: DEFAULT_INFERENCE_PROVIDER.to_string(),
            base_url: DEFAULT_INFERENCE_BASE_URL.to_string(),
            model: DEFAULT_INFERENCE_MODEL.to_string(),
        };
        let result =
            run_inference_with_config(VAST_SOURCE, None, None, None, &config).await;
        assert_eq!(
            result["inference"]["extractor"]["status"],
            "pending-approval"
        );
        assert_eq!(
            result["inference"]["exceptionTranscriber"]["status"],
            "pending-approval"
        );
    }

    #[test]
    fn status_json_and_key_status_lifecycle() {
        assert_eq!(status_for_key(None), "pending-approval");
        assert_eq!(status_for_key(Some("   ")), "pending-approval");
        assert_eq!(status_for_key(Some("secret")), "configured");

        let status = status_json_with_keys(None, Some("secret"));
        assert_eq!(status["passes"]["fortytwo"]["status"], "pending-approval");
        assert_eq!(status["passes"]["zai"]["status"], "configured");
        assert_eq!(status["passes"]["inference"]["status"], "pending-approval");
        assert_eq!(status["accuracyEndpoint"], "/api/accuracy");
        assert!(!status.to_string().contains("secret"));

        let with_inference =
            status_json_with_keys_and_inference(None, None, Some("inference-secret"));
        let inference = &with_inference["passes"]["inference"];
        assert_eq!(
            inference["role"],
            "extractor+exception-transcriber"
        );
        assert_eq!(inference["env"], "INFERENCE_API_KEY");
        assert_eq!(inference["baseUrlEnv"], "INFERENCE_BASE_URL");
        assert_eq!(inference["modelEnv"], "INFERENCE_MODEL");
        assert_eq!(inference["defaultModel"], DEFAULT_INFERENCE_MODEL);
        assert_eq!(inference["status"], "configured");
        assert!(!with_inference
            .to_string()
            .contains("inference-secret"));
    }

    #[test]
    fn extract_content_handles_success_and_malformed_bodies() {
        let ok = json!({"choices": [{"message": {"content": "  {\"exceptions\": []}  "}}]});
        assert_eq!(extract_content(&ok), Some("{\"exceptions\": []}"));
        assert_eq!(extract_content(&json!({"choices": []})), None);
        assert_eq!(extract_content(&json!({"error": "unauthorized"})), None);
    }
}
