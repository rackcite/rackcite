//! Env-gated PostHog server-side analytics. No key = no-op, never blocks a request.
use serde_json::{json, Value};

pub fn status_json() -> Value {
    let configured = std::env::var("POSTHOG_API_KEY").map(|v| !v.trim().is_empty()).unwrap_or(false);
    json!({"provider":"posthog","env":"POSTHOG_API_KEY","hostEnv":"POSTHOG_HOST","status": if configured {"configured"} else {"pending-key"}})
}

/// Fire-and-forget capture; distinct_id is a fixed service id (no user PII).
pub fn capture(event: &'static str, properties: Value) {
    let Ok(key) = std::env::var("POSTHOG_API_KEY") else { return };
    if key.trim().is_empty() { return; }
    let host = std::env::var("POSTHOG_HOST").unwrap_or_else(|_| "https://us.i.posthog.com".to_string());
    tokio::spawn(async move {
        let Ok(client) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(3)).build() else { return };
        let body = json!({"api_key": key, "event": event, "distinct_id": "rackcite-service", "properties": properties});
        let _ = client.post(format!("{}/capture/", host.trim_end_matches('/'))).json(&body).send().await;
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn status_pending_without_key() {
        std::env::remove_var("POSTHOG_API_KEY");
        assert_eq!(super::status_json()["status"], "pending-key");
    }
}
