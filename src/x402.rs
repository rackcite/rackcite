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
// Real x402 exact payloads are ~1-2 KB base64; cap well below proxy header
// limits so oversized headers get a graceful 400 instead of a dropped conn.
pub const MAX_SIGNATURE_HEADER_LEN: usize = 8_192;

#[derive(Clone, Debug)]
pub struct X402Config {
    pub pay_to: String,
    pub facilitator_url: String,
    pub facilitator_url_base: String,
    pub price_atomic: String,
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

        Self {
            pay_to,
            facilitator_url,
            facilitator_url_base,
            price_atomic,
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
/// settle call. Rejects wrong network, scheme, asset, amount, or payTo.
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

    let net = payload_network(payload)
        .ok_or_else(|| "PAYMENT-SIGNATURE payload is missing a network".to_string())?;
    if net != req_net {
        return Err(format!(
            "payment network {net} does not match selected network {req_net}"
        ));
    }
    if let Some(scheme) = payload.get("scheme").and_then(Value::as_str) {
        if !scheme.eq_ignore_ascii_case(req_scheme) {
            return Err(format!("payment scheme {scheme} does not match {req_scheme}"));
        }
    }
    if let Some(accepted) = payload.get("accepted").filter(|v| v.is_object()) {
        if let Some(scheme) = accepted.get("scheme").and_then(Value::as_str) {
            if !scheme.eq_ignore_ascii_case(req_scheme) {
                return Err(format!(
                    "accepted.scheme {scheme} does not match {req_scheme}"
                ));
            }
        }
        if let Some(n) = accepted.get("network").and_then(Value::as_str) {
            if n != req_net {
                return Err(format!("accepted.network {n} does not match {req_net}"));
            }
        }
        if let Some(amount) = accepted.get("amount").and_then(Value::as_str) {
            if amount != req_amount {
                return Err(format!(
                    "accepted.amount {amount} does not match {req_amount}"
                ));
            }
        }
        if let Some(asset) = accepted.get("asset").and_then(Value::as_str) {
            if !addr_eq(asset, req_asset) {
                return Err(format!("accepted.asset {asset} does not match {req_asset}"));
            }
        }
        if let Some(pay_to) = accepted.get("payTo").and_then(Value::as_str) {
            if !addr_eq(pay_to, req_pay_to) {
                return Err(format!("accepted.payTo {pay_to} does not match {req_pay_to}"));
            }
        }
    }
    if let Some(auth) = payload.pointer("/payload/authorization") {
        if let Some(to) = auth.get("to").and_then(Value::as_str) {
            if !addr_eq(to, req_pay_to) {
                return Err(format!(
                    "authorization.to {to} does not match payTo {req_pay_to}"
                ));
            }
        }
        if let Some(value) = auth.get("value").and_then(Value::as_str) {
            if value != req_amount {
                return Err(format!(
                    "authorization.value {value} does not match amount {req_amount}"
                ));
            }
        }
    }
    Ok(())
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
}

impl Facilitator {
    pub fn new(client: reqwest::Client, base_url: &str) -> Self {
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
        }
    }

    pub async fn verify(
        &self,
        payment_payload: &Value,
        payment_requirements: &Value,
    ) -> Result<Value, String> {
        self.post_json("/verify", payment_payload, payment_requirements)
            .await
    }

    pub async fn settle(
        &self,
        payment_payload: &Value,
        payment_requirements: &Value,
    ) -> Result<Value, String> {
        self.post_json("/settle", payment_payload, payment_requirements)
            .await
    }

    async fn post_json(
        &self,
        endpoint: &str,
        payment_payload: &Value,
        payment_requirements: &Value,
    ) -> Result<Value, String> {
        let body = json!({
            "x402Version": 2,
            "paymentPayload": payment_payload,
            "paymentRequirements": payment_requirements,
        });
        let url = format!("{}{}", self.base_url, endpoint);
        let resp = self
            .client
            .post(&url)
            .header("Accept", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Facilitator {endpoint} request failed: {e}"))?;

        let status = resp.status();
        let value: Value = resp
            .json()
            .await
            .map_err(|_| format!("Facilitator {endpoint} returned non-JSON response"))?;

        if !status.is_success() {
            return Err(format!("Facilitator {endpoint} returned HTTP {status}"));
        }
        if !value.is_object() {
            return Err(format!("Facilitator {endpoint} returned invalid payload"));
        }
        Ok(value)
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
    fn rfc3339_conversion_handles_epochs_and_leap_days() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_700_000_000), "2023-11-14T22:13:20Z");
    }
}
