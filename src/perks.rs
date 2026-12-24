use std::{env, time::Duration};

use serde_json::{json, Value};

const PUBLIC_QUICKNODE_RPC: &str = "https://rpc.monad.xyz";
const PUBLIC_ALCHEMY_RPC: &str = "https://rpc1.monad.xyz";
const FORTYTWO_URL: &str = "https://api.fortytwo.network/v1/chat/completions";
const ZAI_URL: &str = "https://api.z.ai/api/paas/v4/chat/completions";
const ZAI_MODEL: &str = "glm-4.6";
const DEFAULT_FORTYTWO_MODEL: &str = "meta-llama/Llama-3.1-8B-Instruct";

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn rpc_status(env_name: &str, public_fallback: &str) -> Value {
    if non_empty_env(env_name).is_some() {
        json!({
            "status": "configured",
            "env": env_name,
            "source": "env",
        })
    } else {
        json!({
            "status": "public-fallback",
            "env": env_name,
            "source": "public-rpc",
            "endpoint": public_fallback,
        })
    }
}

fn provider_status(env_name: &str) -> Value {
    if non_empty_env(env_name).is_some() {
        json!({
            "status": "configured",
            "env": env_name,
        })
    } else {
        json!({
            "status": "pending-approval",
            "env": env_name,
        })
    }
}

/// Reports perk status based solely on environment variable presence.
/// Never includes environment values (RPC URLs may embed API keys).
pub fn status_json() -> Value {
    json!({
        "quicknode": rpc_status("QUICKNODE_RPC_URL", PUBLIC_QUICKNODE_RPC),
        "alchemy": rpc_status("ALCHEMY_RPC_URL", PUBLIC_ALCHEMY_RPC),
        "chainstack": provider_status("CHAINSTACK_RPC_URL"),
        "fortytwo": provider_status("FORTYTWO_API_KEY"),
        "zai": provider_status("ZAI_API_KEY"),
    })
}

/// Optional short LLM summary of a quote comparison. Fail-soft: returns `None`
/// when no provider key is set, on timeout, non-2xx status, or unexpected body.
pub async fn verdict(quotes: &Value) -> Option<String> {
    let (url, api_key, model) = if let Some(key) = non_empty_env("FORTYTWO_API_KEY") {
        let model = non_empty_env("FORTYTWO_MODEL")
            .unwrap_or_else(|| DEFAULT_FORTYTWO_MODEL.to_string());
        (FORTYTWO_URL, key, model)
    } else if let Some(key) = non_empty_env("ZAI_API_KEY") {
        (ZAI_URL, key, ZAI_MODEL.to_string())
    } else {
        return None;
    };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(3))
        .build()
        .ok()?;

    let response = client
        .post(url)
        .bearer_auth(api_key)
        .json(&chat_request_body(&model, quotes))
        .send()
        .await
        .ok()?;

    if !response.status().is_success() {
        return None;
    }

    let body: Value = response.json().await.ok()?;
    extract_content(&body)
}

fn chat_request_body(model: &str, quotes: &Value) -> Value {
    json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": "You summarize comparable H100 GPU rental quotes. In 2-4 plain-text sentences, name the cheapest comparable provider, its hourly and total USD prices, and the main caveats (GPU variant, billing type, source freshness). Use only numbers present in the input; never invent providers or prices."
            },
            {
                "role": "user",
                "content": quotes.to_string(),
            }
        ],
        "temperature": 0.2,
        "max_tokens": 300,
        "stream": false,
    })
}

fn extract_content(body: &Value) -> Option<String> {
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
        Some(content.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_body_uses_openai_chat_shape() {
        let body = chat_request_body(ZAI_MODEL, &json!({"quotes": []}));
        assert_eq!(body["model"], "glm-4.6");
        assert_eq!(body["stream"], false);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
    }

    #[test]
    fn extract_content_handles_success_and_malformed_bodies() {
        let ok = json!({"choices": [{"message": {"content": "  Cheapest is X.  "}}]});
        assert_eq!(extract_content(&ok).as_deref(), Some("Cheapest is X."));
        assert_eq!(extract_content(&json!({"choices": []})), None);
        assert_eq!(extract_content(&json!({"error": "unauthorized"})), None);
    }
}
