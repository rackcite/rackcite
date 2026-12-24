use std::env;

use serde_json::{json, Value};

const PUBLIC_QUICKNODE_RPC: &str = "https://rpc.monad.xyz";
const PUBLIC_ALCHEMY_RPC: &str = "https://rpc1.monad.xyz";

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
