use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Monad mainnet (primary rail).
pub const NETWORK: &str = "eip155:143";
pub const USDC_ASSET: &str = "0x754704Bc059F8C67012fEd69BC8A327a5aafb603";
/// Base mainnet (second rail, same EVM payTo, same 0.02 USDC price).
pub const BASE_NETWORK: &str = "eip155:8453";
/// Canonical Base USDC contract (name "USD Coin", version "2", 6 decimals;
/// verified on-chain via mainnet.base.org eth_call name/version/symbol).
pub const BASE_USDC_ASSET: &str = "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913";
pub const BASE_EIP712_NAME: &str = "USD Coin";
pub const BASE_EIP712_VERSION: &str = "2";
pub const DEFAULT_PAY_TO: &str = "0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D";
pub const DEFAULT_FACILITATOR_URL: &str = "https://x402-facilitator.molandak.org";
/// Keyless facilitator that lists x402Version 2 exact eip155:8453 in /supported.
pub const DEFAULT_FACILITATOR_URL_BASE: &str = "https://facilitator.payai.network";
pub const DEFAULT_PRICE_ATOMIC: &str = "20000";
pub const MAX_TIMEOUT_SECONDS: u64 = 300;
/// Per-call facilitator HTTP timeout. PayAI's /settle waits up to a bounded
/// confirmation budget (documented as currently 100 seconds) before returning
/// `settlement_pending`; the old shared 15s client timeout abandoned
/// settlements that were still confirming. 120s gives headroom above that
/// budget while staying bounded below the 300s maxTimeoutSeconds advertised
/// to payers.
pub const FACILITATOR_TIMEOUT_SECONDS: u64 = 120;
// Real x402 exact payloads are ~1-2 KB base64; cap well below proxy header
// limits so oversized headers get a graceful 400 instead of a dropped conn.
pub const MAX_SIGNATURE_HEADER_LEN: usize = 8_192;

#[derive(Clone, Debug)]
pub struct X402Config {
    pub pay_to: String,
    pub facilitator_url: String,
    pub facilitator_url_base: String,
    pub price_atomic: String,
    pub facilitator_timeout_secs: u64,
}

impl X402Config {
    pub fn from_env() -> Self {
        let pay_to = std::env::var("PAY_TO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_PAY_TO.to_string());
        let facilitator_url = std::env::var("FACILITATOR_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_FACILITATOR_URL.to_string());
        let facilitator_url = facilitator_url.trim_end_matches('/').to_string();
        let facilitator_url_base = std::env::var("FACILITATOR_URL_BASE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_FACILITATOR_URL_BASE.to_string());
        let facilitator_url_base = facilitator_url_base.trim_end_matches('/').to_string();
        let price_atomic = DEFAULT_PRICE_ATOMIC.to_string();
        let facilitator_timeout_secs = std::env::var("FACILITATOR_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(FACILITATOR_TIMEOUT_SECONDS);

        Self {
            pay_to,
            facilitator_url,
            facilitator_url_base,
            price_atomic,
            facilitator_timeout_secs,
        }
    }

    /// Per-network requirements. Returns None for unsupported networks.
    pub fn payment_requirements_for(&self, network: &str) -> Option<Value> {
        match network {
            NETWORK => Some(build_payment_requirements(&self.pay_to, &self.price_atomic)),
            BASE_NETWORK => Some(build_base_payment_requirements(&self.pay_to, &self.price_atomic)),
            _ => None,
        }
    }

    /// Two accepts entries: Monad eip155:143 first, Base eip155:8453 second.
    pub fn payment_requirements_list(&self) -> Vec<Value> {
        vec![
            build_payment_requirements(&self.pay_to, &self.price_atomic),
            build_base_payment_requirements(&self.pay_to, &self.price_atomic),
        ]
    }

    /// Per-network facilitator routing. Returns None for unsupported networks.
    pub fn facilitator_url_for(&self, network: &str) -> Option<&str> {
        match network {
            NETWORK => Some(self.facilitator_url.as_str()),
            BASE_NETWORK => Some(self.facilitator_url_base.as_str()),
            _ => None,
        }
    }

    pub fn challenge(&self, resource_url: &str, error: &str) -> Value {
        build_payment_required_with_accepts(
            resource_url,
            self.payment_requirements_list(),
            error,
        )
    }
}

pub fn build_payment_requirements(pay_to: &str, amount: &str) -> Value {
    json!({
        "scheme": "exact",
        "network": NETWORK,
        "amount": amount,
        "asset": USDC_ASSET,
        "payTo": pay_to,
        "maxTimeoutSeconds": MAX_TIMEOUT_SECONDS,
        "extra": { "name": "USDC", "version": "2" },
    })
}

pub fn build_base_payment_requirements(pay_to: &str, amount: &str) -> Value {
    json!({
        "scheme": "exact",
        "network": BASE_NETWORK,
        "amount": amount,
        "asset": BASE_USDC_ASSET,
        "payTo": pay_to,
        "maxTimeoutSeconds": MAX_TIMEOUT_SECONDS,
        "extra": { "name": BASE_EIP712_NAME, "version": BASE_EIP712_VERSION },
    })
}

pub fn build_payment_required_with_accepts(
    url: &str,
    accepts: Vec<Value>,
    error: &str,
) -> Value {
    json!({
        "x402Version": 2,
        "error": error,
        "resource": {
            "url": url,
            "description": "Comparable sourced H100 GPU rental quotes with a settlement receipt",
            "mimeType": "application/json",
        },
        "accepts": accepts,
    })
}

/// Network named by a payment payload. x402 v2 clients put it in
/// `paymentPayload.accepted.network`; older/simpler shapes use top-level
/// `network`. Returns None when neither is present.
pub fn payload_network(payload: &Value) -> Option<String> {
    payload
        .get("network")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            payload
                .pointer("/accepted/network")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .map(str::to_string)
}

fn addr_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Fail-closed payload/requirement consistency check before any verify or
/// settle call. Requires x402Version 2, a well-typed `accepted` object with
/// string scheme/network/amount/asset/payTo, and a well-typed exact
/// authorization (string from/to/value/validAfter/validBefore/nonce plus
/// non-empty signature). Rejects wrong/missing fields and wrong types instead
/// of silently skipping them.
pub fn validate_payment_payload(payload: &Value, requirements: &Value) -> Result<(), String> {
    let req_net = requirements
        .get("network")
        .and_then(Value::as_str)
        .unwrap_or("");
    let req_scheme = requirements
        .get("scheme")
        .and_then(Value::as_str)
        .unwrap_or("exact");
    let req_amount = requirements
        .get("amount")
        .and_then(Value::as_str)
        .unwrap_or("");
    let req_asset = requirements
        .get("asset")
        .and_then(Value::as_str)
        .unwrap_or("");
    let req_pay_to = requirements
        .get("payTo")
        .and_then(Value::as_str)
        .unwrap_or("");

    match payload.get("x402Version") {
        Some(v) if v.as_u64() == Some(2) => {}
        Some(v) => return Err(format!("x402Version must be 2, got {v}")),
        None => return Err("x402Version must be 2 (missing)".to_string()),
    }

    // Optional top-level scheme/network (legacy/simple shapes) must be strings
    // and must match if present.
    if let Some(v) = payload.get("network") {
        let Some(net) = v.as_str() else {
            return Err("network must be a string".to_string());
        };
        if net != req_net {
            return Err(format!("payment network {net} does not match selected network {req_net}"));
        }
    }
    if let Some(v) = payload.get("scheme") {
        let Some(scheme) = v.as_str() else {
            return Err("scheme must be a string".to_string());
        };
        if !scheme.eq_ignore_ascii_case(req_scheme) {
            return Err(format!("payment scheme {scheme} does not match {req_scheme}"));
        }
    }

    let accepted = payload
        .get("accepted")
        .filter(|v| v.is_object())
        .ok_or_else(|| "paymentPayload.accepted must be an object".to_string())?;
    let req_str = |field: &str| -> Result<&str, String> {
        accepted
            .get(field)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("accepted.{field} must be a string"))
    };
    let scheme = req_str("scheme")?;
    if !scheme.eq_ignore_ascii_case(req_scheme) {
        return Err(format!("accepted.scheme {scheme} does not match {req_scheme}"));
    }
    let net = req_str("network")?;
    if net != req_net {
        return Err(format!("accepted.network {net} does not match {req_net}"));
    }
    let amount = req_str("amount")?;
    if amount != req_amount {
        return Err(format!("accepted.amount {amount} does not match {req_amount}"));
    }
    let asset = req_str("asset")?;
    if !addr_eq(asset, req_asset) {
        return Err(format!("accepted.asset {asset} does not match {req_asset}"));
    }
    let pay_to = req_str("payTo")?;
    if !addr_eq(pay_to, req_pay_to) {
        return Err(format!("accepted.payTo {pay_to} does not match {req_pay_to}"));
    }

    // EIP-712 domain name/version advertised in accepted.extra must match the
    // selected rail when supplied (Base USDC is "USD Coin"/"2", not "USDC").
    if let Some(extra) = accepted.get("extra") {
        if !extra.is_null() && !extra.is_object() {
            return Err("accepted.extra must be an object".to_string());
        }
        if let Some(extra_obj) = extra.as_object() {
            let req_extra = requirements.get("extra");
            for field in ["name", "version"] {
                if let Some(value) = extra_obj.get(field) {
                    let Some(value) = value.as_str() else {
                        return Err(format!("accepted.extra.{field} must be a string"));
                    };
                    if let Some(expected) = req_extra
                        .and_then(|e| e.get(field))
                        .and_then(Value::as_str)
                    {
                        if value != expected {
                            return Err(format!(
                                "accepted.extra.{field} {value} does not match {expected}"
                            ));
                        }
                    }
                }
            }
        }
    }

    let inner = payload
        .get("payload")
        .filter(|v| v.is_object())
        .ok_or_else(|| "paymentPayload.payload must be an object".to_string())?;
    match inner.get("signature").and_then(Value::as_str) {
        Some(sig) if !sig.trim().is_empty() => {}
        _ => return Err("payload.signature must be a non-empty string".to_string()),
    }
    let auth = inner
        .get("authorization")
        .filter(|v| v.is_object())
        .ok_or_else(|| "payload.authorization must be an object".to_string())?;
    let auth_str = |field: &str| -> Result<&str, String> {
        auth.get(field)
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| format!("authorization.{field} must be a non-empty string"))
    };
    let from = auth_str("from")?;
    let _ = from;
    let to = auth_str("to")?;
    if !addr_eq(to, req_pay_to) {
        return Err(format!("authorization.to {to} does not match payTo {req_pay_to}"));
    }
    let value = auth_str("value")?;
    if value != req_amount {
        return Err(format!("authorization.value {value} does not match amount {req_amount}"));
    }
    for field in ["validAfter", "validBefore"] {
        let v = auth_str(field)?;
        if !v.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("authorization.{field} must be a decimal integer string"));
        }
    }
    let _nonce = auth_str("nonce")?;
    Ok(())
}

/// Ensure the facilitator settle response carries the selected network
/// (PAYMENT-RESPONSE must decode to success + transaction + network).
pub fn settle_response_with_network(settle_result: &Value, network: &str) -> Value {
    let mut out = settle_result.clone();
    if let Value::Object(map) = &mut out {
        let missing = map
            .get("network")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if missing {
            map.insert("network".to_string(), Value::String(network.to_string()));
        }
    }
    out
}

/// Network-scoped idempotency/replay key for a payment payload: the network is
/// always part of the key, so the same signed payload cannot collide across
/// rails and replay detection never crosses networks.
pub fn payment_idempotency_key(network: &str, payload: &Value) -> String {
    let sig = payload
        .pointer("/payload/signature")
        .and_then(Value::as_str)
        .unwrap_or("");
    let auth = payload.pointer("/payload/authorization");
    let field = |k: &str| {
        auth.and_then(|a| a.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let canonical = format!(
        "{network}|{sig}|{}|{}|{}|{}|{}|{}",
        field("from"),
        field("to"),
        field("value"),
        field("validAfter"),
        field("validBefore"),
        field("nonce")
    );
    let digest = Sha256::digest(canonical.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{network}:{hex}")
}

pub fn encode_base64_json(value: &Value) -> String {
    STANDARD.encode(serde_json::to_vec(value).unwrap_or_default())
}

pub fn decode_payment_signature(header: &str) -> Result<Value, String> {
    let trimmed = header.trim();
    if trimmed.is_empty() || header.len() > MAX_SIGNATURE_HEADER_LEN {
        return Err("Missing or oversized PAYMENT-SIGNATURE header".to_string());
    }

    let bytes = [
        STANDARD.decode(trimmed),
        STANDARD_NO_PAD.decode(trimmed),
        URL_SAFE.decode(trimmed),
        URL_SAFE_NO_PAD.decode(trimmed),
    ]
    .into_iter()
    .find_map(Result::ok)
    .ok_or_else(|| "PAYMENT-SIGNATURE is not valid base64".to_string())?;

    let payload: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "PAYMENT-SIGNATURE payload is not valid JSON".to_string())?;
    if !payload.is_object() {
        return Err("paymentPayload must be a JSON object".to_string());
    }
    Ok(payload)
}

pub fn verify_succeeded(result: &Value) -> bool {
    result.get("isValid").and_then(Value::as_bool) == Some(true)
}

pub fn settle_succeeded(result: &Value) -> bool {
    result.get("success").and_then(Value::as_bool) == Some(true)
        && result
            .get("transaction")
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
}

pub fn extract_payer(settle: &Value, verify: &Value, payment_payload: &Value) -> Option<String> {
    settle
        .get("payer")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            verify
                .get("payer")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            payment_payload
                .pointer("/payload/authorization/from")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string)
}

pub fn verify_failure_reason(result: &Value) -> String {
    result
        .get("invalidReason")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Payment verification failed")
        .to_string()
}

pub fn settle_failure_reason(result: &Value) -> String {
    result
        .get("errorReason")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Payment settlement failed")
        .to_string()
}

pub struct Facilitator {
    client: reqwest::Client,
    base_url: String,
    timeout: std::time::Duration,
}

/// HTTP reply from a facilitator endpoint. PayAI returns the x402 JSON shape
/// on non-2xx statuses too, so the body is preserved for both verify and
/// settle classification.
#[derive(Clone, Debug)]
pub struct FacilitatorReply {
    pub status: u16,
    pub body: Value,
}


impl Facilitator {
    pub fn new(client: reqwest::Client, base_url: &str, timeout: std::time::Duration) -> Self {
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            timeout,
        }
    }

    pub async fn verify(
        &self,
        payment_payload: &Value,
        payment_requirements: &Value,
    ) -> Result<FacilitatorReply, String> {
        self.post_json("/verify", payment_payload, payment_requirements)
            .await
    }

    pub async fn settle(
        &self,
        payment_payload: &Value,
        payment_requirements: &Value,
    ) -> Result<FacilitatorReply, String> {
        self.post_json("/settle", payment_payload, payment_requirements)
            .await
    }

    async fn post_json(
        &self,
        endpoint: &str,
        payment_payload: &Value,
        payment_requirements: &Value,
    ) -> Result<FacilitatorReply, String> {
        let body = json!({
            "x402Version": 2,
            "paymentPayload": payment_payload,
            "paymentRequirements": payment_requirements,
        });
        let url = format!("{}{}", self.base_url, endpoint);
        // Keyless facilitators: no Authorization header is sent.
        let resp = self
            .client
            .post(&url)
            .timeout(self.timeout)
            .header("Accept", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Facilitator {endpoint} request failed: {e}"))?;

        let status = resp.status().as_u16();
        let value: Value = resp.json().await.map_err(|_| {
            format!("Facilitator {endpoint} returned non-JSON response (HTTP {status})")
        })?;
        if !value.is_object() {
            return Err(format!("Facilitator {endpoint} returned invalid payload"));
        }
        Ok(FacilitatorReply { status, body: value })
    }
}

pub fn rfc3339_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    rfc3339_from_unix(secs)
}

pub fn rfc3339_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if month <= 2 { 1 } else { 0 };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_shape_matches_x402_v2_contract() {
        let cfg = X402Config {
            pay_to: DEFAULT_PAY_TO.to_string(),
            facilitator_url: DEFAULT_FACILITATOR_URL.to_string(),
            facilitator_url_base: DEFAULT_FACILITATOR_URL_BASE.to_string(),
            price_atomic: DEFAULT_PRICE_ATOMIC.to_string(),
            facilitator_timeout_secs: FACILITATOR_TIMEOUT_SECONDS,
        };
        let challenge = cfg.challenge(
            "http://localhost:4020/api/quote?gpu=H100",
            "Payment required",
        );
        assert_eq!(challenge["x402Version"], json!(2));
        assert_eq!(challenge["error"], json!("Payment required"));
        assert_eq!(
            challenge["resource"],
            json!({
                "url": "http://localhost:4020/api/quote?gpu=H100",
                "description": "Comparable sourced H100 GPU rental quotes with a settlement receipt",
                "mimeType": "application/json",
            })
        );
        let accepts = challenge["accepts"].as_array().expect("accepts array");
        assert_eq!(accepts.len(), 2);
        let req = &accepts[0];
        assert_eq!(req["scheme"], json!("exact"));
        assert_eq!(req["network"], json!("eip155:143"));
        assert_eq!(req["amount"], json!("20000"));
        assert_eq!(req["asset"], json!(USDC_ASSET));
        assert_eq!(req["payTo"], json!(DEFAULT_PAY_TO));
        assert_eq!(req["maxTimeoutSeconds"], json!(300));
        assert_eq!(req["extra"], json!({"name": "USDC", "version": "2"}));
        // Second rail: Base USDC, same payTo, same amount, Monad stays first.
        let base = &accepts[1];
        assert_eq!(base["scheme"], json!("exact"));
        assert_eq!(base["network"], json!("eip155:8453"));
        assert_eq!(base["amount"], json!("20000"));
        assert_eq!(base["asset"], json!(BASE_USDC_ASSET));
        assert_eq!(base["payTo"], json!(DEFAULT_PAY_TO));
        assert_eq!(base["maxTimeoutSeconds"], json!(300));
        assert_eq!(base["extra"], json!({"name": "USD Coin", "version": "2"}));
        assert_eq!(accepts[0]["payTo"], accepts[1]["payTo"]);

        let encoded = encode_base64_json(&challenge);
        let decoded: Value = serde_json::from_slice(&STANDARD.decode(encoded).unwrap()).unwrap();
        assert_eq!(decoded, challenge);
    }

    #[test]
    fn decode_payment_signature_accepts_base64_json_object_only() {
        let payload = json!({
            "x402Version": 2,
            "scheme": "exact",
            "network": "eip155:143",
            "payload": {"signature": "0xabc", "authorization": {"from": "0x1234"}}
        });
        let header = encode_base64_json(&payload);
        assert_eq!(decode_payment_signature(&header).unwrap(), payload);

        assert!(decode_payment_signature("").is_err());
        assert!(decode_payment_signature("not base64 !!!").is_err());
        let array_header = STANDARD.encode(b"[1,2,3]");
        assert!(decode_payment_signature(&array_header).is_err());
        let long_header = "A".repeat(MAX_SIGNATURE_HEADER_LEN + 1);
        assert!(decode_payment_signature(&long_header).is_err());
    }

    #[test]
    fn unpaid_and_fail_closed_helpers() {
        let cfg = X402Config {
            pay_to: DEFAULT_PAY_TO.to_string(),
            facilitator_url: DEFAULT_FACILITATOR_URL.to_string(),
            facilitator_url_base: DEFAULT_FACILITATOR_URL_BASE.to_string(),
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: FACILITATOR_TIMEOUT_SECONDS,
        };
        let unpaid = cfg.challenge("http://localhost/api/quote", "Payment required");
        assert_eq!(unpaid["accepts"][0]["amount"], json!("20000"));

        assert!(verify_succeeded(&json!({"isValid": true, "payer": "0x1"})));
        assert!(!verify_succeeded(&json!({"isValid": false})));
        assert!(!verify_succeeded(&json!({})));

        assert!(settle_succeeded(&json!({"success": true, "transaction": "0xdead"})));
        assert!(!settle_succeeded(&json!({"success": true, "transaction": ""})));
        assert!(!settle_succeeded(&json!({"success": false, "transaction": "0xdead"})));
        assert!(!settle_succeeded(&json!({"success": false, "errorReason": "insufficient funds"})));
        assert_eq!(
            settle_failure_reason(&json!({"errorReason": "insufficient funds"})),
            "insufficient funds"
        );
        assert_eq!(verify_failure_reason(&json!({})), "Payment verification failed");

        let settle = json!({"success": true, "transaction": "0xabc"});
        let verify = json!({"isValid": true, "payer": "0xverify"});
        let payload = json!({"payload": {"authorization": {"from": "0xfrom"}}});
        assert_eq!(
            extract_payer(&settle, &verify, &payload).as_deref(),
            Some("0xverify")
        );
        let settle_with_payer = json!({"success": true, "transaction": "0xabc", "payer": "0xsettle"});
        assert_eq!(
            extract_payer(&settle_with_payer, &verify, &payload).as_deref(),
            Some("0xsettle")
        );
        assert_eq!(
            extract_payer(&settle, &json!({}), &payload).as_deref(),
            Some("0xfrom")
        );
    }

    fn base_payload(requirements: &Value) -> Value {
        json!({
            "x402Version": 2,
            "accepted": requirements.clone(),
            "payload": {
                "signature": "0xsig",
                "authorization": {
                    "from": "0x1111111111111111111111111111111111111111",
                    "to": requirements["payTo"],
                    "value": requirements["amount"],
                    "validAfter": "0",
                    "validBefore": "9999999999",
                    "nonce": "0x01"
                }
            }
        })
    }

    #[test]
    fn per_network_requirements_and_facilitator_routing() {
        let cfg = X402Config {
            pay_to: DEFAULT_PAY_TO.to_string(),
            facilitator_url: "https://monad-fac.example".to_string(),
            facilitator_url_base: "https://base-fac.example".to_string(),
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: FACILITATOR_TIMEOUT_SECONDS,
        };
        assert_eq!(cfg.facilitator_url_for("eip155:143"), Some("https://monad-fac.example"));
        assert_eq!(cfg.facilitator_url_for("eip155:8453"), Some("https://base-fac.example"));
        assert_eq!(cfg.facilitator_url_for("eip155:1"), None);
        assert!(cfg.payment_requirements_for("eip155:143").is_some());
        let base = cfg.payment_requirements_for("eip155:8453").unwrap();
        assert_eq!(base["asset"], BASE_USDC_ASSET);
        assert_eq!(base["extra"]["name"], "USD Coin");
        assert_eq!(base["extra"]["version"], "2");
        assert!(cfg.payment_requirements_for("eip155:1").is_none());
    }

    #[test]
    fn payload_network_validation_rejects_mismatches() {
        let cfg = X402Config {
            pay_to: DEFAULT_PAY_TO.to_string(),
            facilitator_url: DEFAULT_FACILITATOR_URL.to_string(),
            facilitator_url_base: DEFAULT_FACILITATOR_URL_BASE.to_string(),
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: FACILITATOR_TIMEOUT_SECONDS,
        };
        let base_req = cfg.payment_requirements_for(BASE_NETWORK).unwrap();
        let good = base_payload(&base_req);
        assert_eq!(payload_network(&good).as_deref(), Some(BASE_NETWORK));
        assert!(validate_payment_payload(&good, &base_req).is_ok());

        // Wrong asset.
        let mut bad_asset = good.clone();
        bad_asset["accepted"]["asset"] = json!(USDC_ASSET);
        assert!(validate_payment_payload(&bad_asset, &base_req)
            .unwrap_err()
            .contains("accepted.asset"));

        // Wrong amount.
        let mut bad_amount = good.clone();
        bad_amount["accepted"]["amount"] = json!("10000");
        assert!(validate_payment_payload(&bad_amount, &base_req).is_err());
        let mut bad_auth_value = good.clone();
        bad_auth_value["payload"]["authorization"]["value"] = json!("1");
        assert!(validate_payment_payload(&bad_auth_value, &base_req).is_err());

        // Wrong payTo.
        let mut bad_payto = good.clone();
        bad_payto["accepted"]["payTo"] = json!("0x0000000000000000000000000000000000000001");
        assert!(validate_payment_payload(&bad_payto, &base_req).is_err());
        let mut bad_auth_to = good.clone();
        bad_auth_to["payload"]["authorization"]["to"] = json!("0x0000000000000000000000000000000000000001");
        assert!(validate_payment_payload(&bad_auth_to, &base_req).is_err());

        // Payload for Monad does not validate against Base requirements.
        let monad_req = cfg.payment_requirements_for(NETWORK).unwrap();
        let monad_payload = base_payload(&monad_req);
        assert!(validate_payment_payload(&monad_payload, &base_req).is_err());
        assert!(validate_payment_payload(&monad_payload, &monad_req).is_ok());

        // Missing network fails closed.
        let no_net = json!({"payload": {"signature": "0x"}});
        assert!(payload_network(&no_net).is_none());
        assert!(validate_payment_payload(&no_net, &base_req).is_err());
    }

    #[test]
    fn idempotency_key_is_network_scoped() {
        let payload = json!({
            "accepted": {"network": "eip155:8453"},
            "payload": {"signature": "0xabc", "authorization": {"from": "0x1", "to": "0x2", "value": "20000", "nonce": "0x9"}}
        });
        let base_key = payment_idempotency_key(BASE_NETWORK, &payload);
        let monad_key = payment_idempotency_key(NETWORK, &payload);
        assert!(base_key.starts_with("eip155:8453:"));
        assert!(monad_key.starts_with("eip155:143:"));
        assert_ne!(base_key, monad_key);
        assert_eq!(base_key, payment_idempotency_key(BASE_NETWORK, &payload));
    }

    #[test]
    fn validation_enforces_version_types_and_base_eip712_extra() {
        let cfg = X402Config {
            pay_to: DEFAULT_PAY_TO.to_string(),
            facilitator_url: DEFAULT_FACILITATOR_URL.to_string(),
            facilitator_url_base: DEFAULT_FACILITATOR_URL_BASE.to_string(),
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: FACILITATOR_TIMEOUT_SECONDS,
        };
        let base_req = cfg.payment_requirements_for(BASE_NETWORK).unwrap();
        let good = base_payload(&base_req);
        assert!(validate_payment_payload(&good, &base_req).is_ok());

        // x402Version is enforced (missing, v1, wrong type).
        let mut v = good.clone();
        v.as_object_mut().unwrap().remove("x402Version");
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["x402Version"] = json!(1);
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["x402Version"] = json!("2");
        assert!(validate_payment_payload(&v, &base_req).is_err());

        // Non-string / missing accepted fields are rejected, not skipped.
        let mut v = good.clone();
        v["accepted"]["amount"] = json!(20000);
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["accepted"]["asset"] = json!(BASE_USDC_ASSET.to_ascii_lowercase());
        assert!(validate_payment_payload(&v, &base_req).is_ok(), "hex asset compare is case-insensitive");
        let mut v = good.clone();
        v["accepted"].as_object_mut().unwrap().remove("payTo");
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["accepted"]["network"] = json!(8453);
        assert!(validate_payment_payload(&v, &base_req).is_err());

        // Wrong EIP-712 name on Base ("USDC") is rejected before facilitator calls.
        let mut v = good.clone();
        v["accepted"]["extra"]["name"] = json!("USDC");
        let err = validate_payment_payload(&v, &base_req).unwrap_err();
        assert!(err.contains("accepted.extra.name"), "err={err}");
        // Non-string extra field rejected.
        let mut v = good.clone();
        v["accepted"]["extra"]["version"] = json!(2);
        assert!(validate_payment_payload(&v, &base_req).is_err());

        // Authorization fields must be present strings; numeric value rejected.
        let mut v = good.clone();
        v["payload"]["authorization"]["value"] = json!(20000);
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["payload"]["authorization"]["validBefore"] = json!("not-a-number");
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["payload"]["authorization"].as_object_mut().unwrap().remove("nonce");
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["payload"]["signature"] = json!("");
        assert!(validate_payment_payload(&v, &base_req).is_err());

        // Top-level network/scheme, when present, must be strings and match.
        let mut v = good.clone();
        v["network"] = json!(NETWORK);
        assert!(validate_payment_payload(&v, &base_req).is_err());
        let mut v = good.clone();
        v["network"] = json!(BASE_NETWORK);
        v["scheme"] = json!("exact");
        assert!(validate_payment_payload(&v, &base_req).is_ok());
    }

    #[test]
    fn settle_response_network_fallback_and_failure_classification() {
        let missing = json!({"success": true, "transaction": "0xabc"});
        let filled = settle_response_with_network(&missing, BASE_NETWORK);
        assert_eq!(filled["network"], BASE_NETWORK);
        assert_eq!(filled["success"], true);
        assert_eq!(filled["transaction"], "0xabc");
        let present = json!({"success": true, "transaction": "0xabc", "network": "eip155:143"});
        assert_eq!(
            settle_response_with_network(&present, BASE_NETWORK)["network"],
            "eip155:143"
        );
        let empty = json!({"success": true, "transaction": "0xabc", "network": ""});
        assert_eq!(
            settle_response_with_network(&empty, BASE_NETWORK)["network"],
            BASE_NETWORK
        );
    }

    #[test]
    fn base_eip712_throwaway_key_payload_is_byte_faithful_and_validates() {
        use crate::x402::test_support::*;
        let cfg = X402Config {
            pay_to: DEFAULT_PAY_TO.to_string(),
            facilitator_url: DEFAULT_FACILITATOR_URL.to_string(),
            facilitator_url_base: DEFAULT_FACILITATOR_URL_BASE.to_string(),
            price_atomic: "20000".to_string(),
            facilitator_timeout_secs: FACILITATOR_TIMEOUT_SECONDS,
        };
        let base_req = cfg.payment_requirements_for(BASE_NETWORK).unwrap();
        let key = throwaway_signing_key();
        let payload = base_signed_payload(&base_req, &key);
        assert!(validate_payment_payload(&payload, &base_req).is_ok());

        let auth = &payload["payload"]["authorization"];
        let from = auth["from"].as_str().unwrap();
        let to = auth["to"].as_str().unwrap();
        let value = auth["value"].as_str().unwrap();
        let valid_after = auth["validAfter"].as_str().unwrap();
        let valid_before = auth["validBefore"].as_str().unwrap();
        let nonce = auth["nonce"].as_str().unwrap();
        let signature = payload["payload"]["signature"].as_str().unwrap();

        // Exact Base domain: name "USD Coin", version "2", chainId 8453,
        // verifyingContract Base USDC.
        let digest = eip712_digest(
            "USD Coin",
            "2",
            8453,
            BASE_USDC_ASSET,
            from,
            to,
            value,
            valid_after,
            valid_before,
            nonce,
        );
        assert_eq!(recover_address(&digest, signature), from);
        assert_eq!(address_from_key(&key), from);

        // A name mismatch ("USDC" on Base) yields a different digest and does
        // not recover the payer: this is the exact bug a wrong domain would cause.
        let wrong = eip712_digest(
            "USDC",
            "2",
            8453,
            BASE_USDC_ASSET,
            from,
            to,
            value,
            valid_after,
            valid_before,
            nonce,
        );
        assert_ne!(digest, wrong);
        assert_ne!(recover_address(&wrong, signature), from);

        // Authorization fields and accepted requirements are preserved exactly.
        assert_eq!(to, DEFAULT_PAY_TO);
        assert_eq!(value, "20000");
        assert_eq!(payload["accepted"]["asset"], BASE_USDC_ASSET);
        assert_eq!(payload["accepted"]["extra"]["name"], "USD Coin");
        assert_eq!(payload["accepted"]["extra"]["version"], "2");
    }

    #[test]
    fn rfc3339_conversion_handles_epochs_and_leap_days() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_700_000_000), "2023-11-14T22:13:20Z");
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use k256::ecdsa::signature::hazmat::PrehashSigner;
    use k256::ecdsa::{RecoveryId, SigningKey, VerifyingKey};
    use sha3::{Digest as Sha3Digest, Keccak256};

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn hex_decode(s: &str) -> Vec<u8> {
        let s = s.trim_start_matches("0x");
        assert!(s.len().is_multiple_of(2), "even hex length");
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex byte"))
            .collect()
    }

    pub fn keccak256(data: &[u8]) -> [u8; 32] {
        let mut h = Keccak256::new();
        h.update(data);
        h.finalize().into()
    }

    fn address_word(addr: &str) -> [u8; 32] {
        let hex = addr.trim_start_matches("0x");
        let bytes = hex_decode(hex);
        assert_eq!(bytes.len(), 20, "address must be 20 bytes");
        let mut word = [0u8; 32];
        word[12..].copy_from_slice(&bytes);
        word
    }

    fn u256_word_decimal(v: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        let mut value: u128 = v.parse().expect("u128 test value");
        let mut i = 32;
        while value > 0 {
            i -= 1;
            out[i] = (value & 0xff) as u8;
            value >>= 8;
        }
        out
    }

    fn bytes32_word(hex_value: &str) -> [u8; 32] {
        let hex = hex_value.trim_start_matches("0x");
        let bytes = hex_decode(hex);
        let mut word = [0u8; 32];
        let start = 32usize.saturating_sub(bytes.len());
        word[start..].copy_from_slice(&bytes[bytes.len().saturating_sub(32)..]);
        word
    }

    fn concat(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in parts {
            out.extend_from_slice(p);
        }
        out
    }

    pub fn address_from_key(key: &SigningKey) -> String {
        let pubkey = key.verifying_key().to_encoded_point(false);
        let hash = keccak256(&pubkey.as_bytes()[1..]);
        format!("0x{}", hex_encode(&hash[12..]))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn eip712_digest(
        domain_name: &str,
        domain_version: &str,
        chain_id: u64,
        verifying_contract: &str,
        from: &str,
        to: &str,
        value: &str,
        valid_after: &str,
        valid_before: &str,
        nonce: &str,
    ) -> [u8; 32] {
        let domain_typehash = keccak256(
            b"EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)",
        );
        let name_hash = keccak256(domain_name.as_bytes());
        let version_hash = keccak256(domain_version.as_bytes());
        let chain_word = u256_word_decimal(&chain_id.to_string());
        let contract_word = address_word(verifying_contract);
        let domain_sep = keccak256(&concat(&[
            &domain_typehash,
            &name_hash,
            &version_hash,
            &chain_word,
            &contract_word,
        ]));

        let auth_typehash = keccak256(
            b"TransferWithAuthorization(address from,address to,uint256 value,uint256 validAfter,uint256 validBefore,bytes32 nonce)",
        );
        let struct_hash = keccak256(&concat(&[
            &auth_typehash,
            &address_word(from),
            &address_word(to),
            &u256_word_decimal(value),
            &u256_word_decimal(valid_after),
            &u256_word_decimal(valid_before),
            &bytes32_word(nonce),
        ]));
        keccak256(&concat(&[&[0x19, 0x01], &domain_sep, &struct_hash]))
    }

    pub fn sign_digest(key: &SigningKey, digest: &[u8; 32]) -> (String, RecoveryId) {
        let (sig, recid): (k256::ecdsa::Signature, RecoveryId) =
            key.sign_prehash(digest).expect("sign prehash");
        let mut bytes = sig.to_bytes().to_vec();
        bytes.push(27 + recid.to_byte());
        (format!("0x{}", hex_encode(&bytes)), recid)
    }

    pub fn recover_address(digest: &[u8; 32], signature_hex: &str) -> String {
        let bytes = hex_decode(signature_hex);
        let sig = k256::ecdsa::Signature::from_slice(&bytes[..64]).expect("sig r||s");
        let v = bytes[64];
        let recid = RecoveryId::from_byte(v - 27).expect("recid");
        let vk = VerifyingKey::recover_from_prehash(digest, &sig, recid).expect("recover");
        let pubkey = vk.to_encoded_point(false);
        let hash = keccak256(&pubkey.as_bytes()[1..]);
        format!("0x{}", hex_encode(&hash[12..]))
    }

    /// Throwaway deterministic test key; never a real wallet and never funded.
    pub fn throwaway_signing_key() -> SigningKey {
        SigningKey::from_slice(&[0x42u8; 32]).expect("throwaway scalar")
    }

    pub fn base_signed_payload(requirements: &Value, key: &SigningKey) -> Value {
        let from = address_from_key(key);
        let to = requirements["payTo"].as_str().unwrap();
        let value = requirements["amount"].as_str().unwrap();
        let valid_after = "0";
        let valid_before = "4102444800"; // 2100-01-01, far future test value
        let nonce = format!("0x{}", "11".repeat(32));
        let name = requirements["extra"]["name"].as_str().unwrap();
        let version = requirements["extra"]["version"].as_str().unwrap();
        let digest = eip712_digest(
            name,
            version,
            8453,
            requirements["asset"].as_str().unwrap(),
            &from,
            to,
            value,
            valid_after,
            valid_before,
            &nonce,
        );
        let (signature, _) = sign_digest(key, &digest);
        json!({
            "x402Version": 2,
            "accepted": requirements.clone(),
            "payload": {
                "signature": signature,
                "authorization": {
                    "from": from,
                    "to": to,
                    "value": value,
                    "validAfter": valid_after,
                    "validBefore": valid_before,
                    "nonce": nonce
                }
            }
        })
    }
}
