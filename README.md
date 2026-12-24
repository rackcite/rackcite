<p align="center">
  <img src="docs/logo/logo-wordmark.png" alt="RackCite — H100 quotes, cited" width="640">
</p>

# RackCite

[![CI](https://img.shields.io/github/actions/workflow/status/rackcite/rackcite/ci.yml?branch=main&label=CI)](https://github.com/rackcite/rackcite/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Rust-2021%20edition-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-brightgreen)](https://opensource.org/licenses/MIT)
[![Monad](https://img.shields.io/badge/Monad-Mainnet%20%C2%B7%20Chain%20143-836EF9)](https://monad.xyz/)
[![x402](https://img.shields.io/badge/x402-v2%20exact-blue)](https://x402.org/)

RackCite is a paid H100 GPU rental quote comparison API built in Rust with [axum](https://github.com/tokio-rs/axum), settled via [x402](https://x402.org/) on **Monad mainnet**.

An agent requests a quote for a specific GPU variant and billing mode, pays **0.02 USDC** through x402, and receives a comparable price comparison. Every quote row carries its own `sourceUrl` and `checkedAt` timestamp. A free redacted preview is available without payment.

## How payment works (x402 v2, `exact`)

| Constant | Value |
| --- | --- |
| Network | `eip155:143` (Monad mainnet) |
| Asset | USDC `0x754704Bc059F8C67012fEd69BC8A327a5aafb603` (6 decimals) |
| EIP-712 domain | `name: "USDC"`, `version: "2"` |
| Default price | `20000` atomic units = `0.02 USDC` |
| Default `payTo` | `0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D` |
| Default facilitator | `https://x402-facilitator.molandak.org` |

1. Unpaid `GET /api/quote` returns HTTP `402` with a `PAYMENT-REQUIRED` header containing base64-encoded JSON (the body carries the same JSON). Each entry in `accepts` specifies `scheme: "exact"`, `network: "eip155:143"`, `amount`, `asset`, `payTo`, `maxTimeoutSeconds: 300`, and `extra: { "name": "USDC", "version": "2" }`.
2. The client pays and retries with `PAYMENT-SIGNATURE: <base64(paymentPayload)>`.
3. The server posts `{ x402Version: 2, paymentPayload, paymentRequirements }` to the facilitator's `/verify` and `/settle` endpoints.
4. On successful settlement, RackCite stores a receipt (`id`, `txHash`, `payer`, `amount`, `network`, `asset`, `resource`, `settledAt`), returns the comparison plus receipt, and sets `PAYMENT-RESPONSE` to base64-encoded settlement JSON.
5. On any facilitator failure or verification failure, the server fails closed with HTTP `402` and no paid quote data.

## Endpoints

| Method | Path | Payment | Description |
| --- | --- | --- | --- |
| `GET` | `/` | Free | Minimal landing HTML page |
| `GET` | `/health` | Free | Liveness check: `{"ok":true,"service":"rackcite"}` |
| `GET` | `/api/preview` | Free | Redacted sample quote response |
| `GET` | `/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand` | x402 | `402` challenge unpaid; comparison + receipt once settled |
| `GET` | `/receipts` | Free | Public list of settled receipts |
| `GET` | `/openapi.json` | Free | OpenAPI specification |
| `GET` | `/docs` | Free | HTML API documentation |
| `GET` | `/status` | Free | Perk and RPC configuration status (env presence only, never secret values) |

Quote parameters:

- `gpu` — GPU model, e.g. `H100`
- `hours` — rental duration in hours, e.g. `168` (one week)
- `variant` — GPU variant, e.g. `SXM` or `PCIe` (only matching variants are compared)
- `billing` — billing type, e.g. `on-demand` (only matching billing modes are compared)

## curl examples

```bash
BASE=http://localhost:4020

# Health check
curl -s "$BASE/health"

# Free redacted preview
curl -s "$BASE/api/preview"

# Unpaid request: returns HTTP 402 and PAYMENT-REQUIRED header
curl -i -s "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"

# Paid retry: PAYMENT_SIGNATURE holds base64-encoded paymentPayload from your x402 client
PAYMENT_SIGNATURE="<base64-payment-payload>"
curl -i -s \
  -H "PAYMENT-SIGNATURE: $PAYMENT_SIGNATURE" \
  "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"

# Public settled receipts, spec, docs, and perk status
curl -s "$BASE/receipts"
curl -s "$BASE/openapi.json"
curl -s "$BASE/docs"
curl -s "$BASE/status"
```

## Configuration

All configuration is via environment variables. Never commit API keys or RPC URLs containing credentials.

| Variable | Default | Required | Purpose |
| --- | --- | --- | --- |
| `PORT` | `4020` | No | HTTP listen port |
| `PAY_TO` | `0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D` | No | USDC recipient address |
| `FACILITATOR_URL` | `https://x402-facilitator.molandak.org` | No | x402 facilitator base URL |
| `PRICE_ATOMIC` | `20000` | No | Price in USDC atomic units (6 decimals) |
| `RECEIPTS_FILE` | `data/receipts.json` | No | JSON file used to persist settled receipts |
| `QUICKNODE_RPC_URL` | unset (falls back to public RPC) | No | Dedicated QuickNode Monad RPC endpoint |
| `ALCHEMY_RPC_URL` | unset (falls back to public RPC) | No | Dedicated Alchemy Monad RPC endpoint |
| `CHAINSTACK_RPC_URL` | unset | No | Chainstack RPC endpoint (pending-approval perk) |
| `FORTYTWO_API_KEY` | unset | No | Fortytwo API key for optional quote verdict summaries |
| `ZAI_API_KEY` | unset | No | Z.ai API key for optional quote verdict summaries (fallback when Fortytwo key is unset) |

Optional: `FORTYTWO_MODEL` overrides the default Fortytwo model ID (`meta-llama/Llama-3.1-8B-Instruct`).

## Perks and provider status

`GET /status` reports configuration status from **environment variable presence only** — it never returns environment values, and it does not probe live endpoints.

| Perk | Env variable | Status when set | Status when unset | Role |
| --- | --- | --- | --- | --- |
| QuickNode | `QUICKNODE_RPC_URL` | `configured` | `public-fallback` (uses public `https://rpc.monad.xyz`) | Monad RPC access; works without a dedicated key via public RPC |
| Alchemy | `ALCHEMY_RPC_URL` | `configured` | `public-fallback` (uses public `https://rpc1.monad.xyz`) | Monad RPC access; works without a dedicated key via public RPC |
| Chainstack | `CHAINSTACK_RPC_URL` | `configured` | `pending-approval` | Optional RPC provider; not required for core quote comparison |
| Fortytwo | `FORTYTWO_API_KEY` | `configured` | `pending-approval` | Optional LLM verdict via `https://api.fortytwo.network/v1/chat/completions` |
| Z.ai | `ZAI_API_KEY` | `configured` | `pending-approval` | Optional LLM verdict (`glm-4.6`) via `https://api.z.ai/api/paas/v4/chat/completions` when Fortytwo key is not set |

The optional `verdict` helper uses an 8-second timeout and fails soft (`None`) on timeouts, HTTP errors, or unexpected responses.

## Running locally and with Docker

```bash
# Tests and release build (CI runs the same commands; no rustfmt gate)
cargo test
cargo build --release

# Start the server (defaults to port 4020)
cargo run --release

# Docker
docker build -t rackcite .
docker run --rm -p 4020:4020 -e PAY_TO=0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D rackcite
```

The Docker image is multi-stage (`rust:1-slim` builder, `debian:bookworm-slim` runtime), runs as a non-root `rackcite` user, listens on port `4020`, and bundles `data/quotes.json` for fallback pricing. Mount a writable volume at `/app/data` if you want receipts to persist across container restarts.

## Limitations

- **Quote freshness and availability:** Live RunPod public pricing is attempted with a short timeout. If live pricing fails, RackCite serves a curated snapshot (RunPod Secure/Community, Vast.ai median, Lambda, checked 2026-12-24). Always inspect `sourceType`, `sourceUrl`, and `checkedAt` per quote row.
- **Comparability:** Rows are compared only when `variant` and `billing` match the request. Non-comparable rows are excluded from the ranking and explained in `notes`.
- **Market variance:** Listed prices do not guarantee inventory, regional availability, spot capacity, or identical network/storage terms at deploy time. Vast.ai figures are marketplace medians/typical values and fluctuate.
- **Settlement dependency:** Paid access requires a reachable facilitator and Monad mainnet settlement. Facilitator outages fail closed; RackCite never serves paid data without settlement.
- **File-backed receipts:** Receipts are stored in a local JSON file (`RECEIPTS_FILE`), not a replicated database. Use durable storage in production.
- **Status endpoint scope:** `/status` reflects environment configuration and fallback labels (`public-fallback`, `pending-approval`), not live RPC health checks or proof of third-party approval.
- **Optional AI verdicts:** LLM summaries are non-authoritative convenience text; quoted prices always come from `compare_quotes`, never from an LLM.

> Receipt storage is single-writer by design: run one RackCite process per RECEIPTS_FILE. The curated quote snapshot is embedded in the binary, so mounting a writable receipts directory never removes fallback pricing.
