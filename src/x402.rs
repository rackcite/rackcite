use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use serde_json::{json, Value};

pub const NETWORK: &str = "eip155:143";
pub const USDC_ASSET: &str = "0x754704Bc059F8C67012fEd69BC8A327a5aafb603";
pub const DEFAULT_PAY_TO: &str = "0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D";
pub const DEFAULT_FACILITATOR_URL: &str = "https://x402-facilitator.molandak.org";
pub const DEFAULT_PRICE_ATOMIC: &str = "20000";
pub const MAX_TIMEOUT_SECONDS: u64 = 300;
// Real x402 exact payloads are ~1-2 KB base64; cap well below proxy header
// limits so oversized headers get a graceful 400 instead of a dropped conn.
pub const MAX_SIGNATURE_HEADER_LEN: usize = 8_192;

#[derive(Clone, Debug)]
pub struct X402Config {
    pub pay_to: String,
    pub facilitator_url: String,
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
        let price_atomic = DEFAULT_PRICE_ATOMIC.to_string();

        Self {
            pay_to,
            facilitator_url,
            price_atomic,
        }
    }

    pub fn payment_requirements(&self) -> Value {
        build_payment_requirements(&self.pay_to, &self.price_atomic)
    }

    pub fn challenge(&self, resource_url: &str, error: &str) -> Value {
        build_payment_required(resource_url, &self.pay_to, &self.price_atomic, error)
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

pub fn build_payment_required(url: &str, pay_to: &str, amount: &str, error: &str) -> Value {
    json!({
        "x402Version": 2,
        "error": error,
        "resource": {
            "url": url,
            "description": "Comparable sourced H100 GPU rental quotes with a settlement receipt",
            "mimeType": "application/json",
        },
        "accepts": [build_payment_requirements(pay_to, amount)],
    })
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
        assert_eq!(accepts.len(), 1);
        let req = &accepts[0];
        assert_eq!(req["scheme"], json!("exact"));
        assert_eq!(req["network"], json!("eip155:143"));
        assert_eq!(req["amount"], json!("20000"));
        assert_eq!(req["asset"], json!(USDC_ASSET));
        assert_eq!(req["payTo"], json!(DEFAULT_PAY_TO));
        assert_eq!(req["maxTimeoutSeconds"], json!(300));
        assert_eq!(req["extra"], json!({"name": "USDC", "version": "2"}));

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

    #[test]
    fn rfc3339_conversion_handles_epochs_and_leap_days() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_700_000_000), "2023-11-14T22:13:20Z");
    }
}
