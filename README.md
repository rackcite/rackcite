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

An agent requests a quote for a specific GPU variant and billing mode, pays **0.02 USDC** through x402, and receives a comparable price comparison. Every quote row carries its own `sourceUrl`, `checkedAt` timestamp, exact `sourcePassage`, and a recomputable SHA-256 `snapshotHash`. A free redacted preview and a free fixed replay example with full passages and hashes are available without payment.

## Source passages and snapshot hashes

Each row in `quotes` (and in `rejectedQuotes`) includes:

- `sourcePassage`: the evidence behind the price.
  - `provider-page` rows carry the verbatim provider passage (e.g. from a curated or replay snapshot).
  - `live-api-field` rows carry the exact GraphQL field reference, e.g. `gpuTypes[id="NVIDIA H100 80GB HBM3"].securePrice = 4.39` or `...communityPrice = 2.69`.
  - If a curated row has no stored passage, RackCite synthesizes a deterministic summary (`{provider} {gpu} {variant} {billing}: ${price:.2} per GPU-hour (checked {checked_at}, source {source_url})`) and labels its kind `curated-snapshot` — generated text is never presented as a verbatim provider quote.
- `sourcePassageKind`: `provider-page`, `live-api-field`, `curated-snapshot`, or `redacted` (preview only).
- `snapshotHash` and `snapshotHashAlgorithm` (`"sha256"`): lowercase hex SHA-256 of the canonical UTF-8 string below. Anyone can recompute it to verify a quote has not been altered:

```text
provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage
```

Fields are joined with `|` in the exact order above, and `priceCents` is the rounded integer cents of the hourly price (`round(pricePerHourUsd * 100)`). In `/api/preview` responses, each row carries `sourcePassage: null`, `sourcePassageKind: "redacted"`, and a `snapshotHash` computed over fixed redacted-sample fields (`priceCents` `0`, empty URL/passage strings) — no exact price or passage is exposed or hashed.

Accepted rows also carry `gpu`, `variant`, `billing`, and `comparable: true`. Rows rejected for variant mismatch, billing mismatch, or invalid price (and matching the requested GPU) appear in `rejectedQuotes` with `comparable: false` and a `rejectionReasons` array of strings. Rejected rows are never ranked or mixed into `quotes`, and the human-readable `notes` array still explains rejections.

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
| `GET` | `/api/preview` | Free | Redacted sample quote response (`sourcePassage: null`, redacted `snapshotHash`, no exact prices) |
| `GET` | `/api/replay` | Free | Deterministic fixed example with exact passages, hashes, and rejected rows |
| `GET` | `/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand` | x402 | `402` challenge unpaid; comparison + receipt once settled |
| `GET` | `/receipts` | Free | Public list of settled receipts |
| `GET` | `/openapi.json` | Free | OpenAPI specification |
| `GET` | `/docs` | Free | HTML API documentation |
| `GET` | `/status` | Free | Perk, RPC, and inference pass configuration status (env presence only, never secret values) |
| `GET` | `/api/accuracy` | Free | Label accuracy report: live deterministic baseline metrics plus model pass status (`modelAccuracy: null` until measured) |

Quote parameters:

- `gpu` — GPU model, e.g. `H100`
- `hours` — rental duration in hours, e.g. `168` (one week)
- `variant` — GPU variant, e.g. `SXM` or `PCIe` (only matching variants are compared)
- `billing` — billing type, e.g. `on-demand` (only matching billing modes are compared)

### Free replay example (`GET /api/replay`)

RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price.

Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52.

Proof links (also returned in the response's `proof` field):

- Live replay (free, no payment): https://rackcite.sieralabs.com/api/replay
- Mainnet quote challenge: https://rackcite.sieralabs.com/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand — unpaid GET returns the live HTTP 402 x402 challenge on Monad mainnet (`eip155:143`, 0.02 USDC). No mainnet payment or settlement is claimed.
- Receipts: https://rackcite.sieralabs.com/receipts
- Testnet settlement — **Testnet only** (Monad testnet `eip155:10143`): one x402 exact settle of 0.02 USDC proved the paid flow end to end. This is not a mainnet payment.
  - Tx hash: `0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c`
  - Receipt ID: `4e9c929b-e22c-4ac3-b3ea-3721b527d7b4`

`GET /api/replay` takes no parameters, requires no payment, makes no network calls, and always returns the same fixed example (`generatedAt: "2026-12-24T00:00:00Z"`, `replay: true`, `free: true`, `example: true`) for H100 SXM on-demand over 168 hours:

- Accepted `quotes` (ranked cheapest first, both `sourcePassageKind: "provider-page"`):
  - **Hyperstack** at **$3.84/h → $645.12 total** — passage `"NVIDIA H100 SXM is available on demand from $3.84 per hour."` (`cheapestProvider: "Hyperstack"`)
  - **RunPod Secure** at **$4.39/h → $737.52 total** — passage `"Rent NVIDIA H100 SXM GPUs from $4.39 /hr"` (`savingsVsMostExpensiveUsd: 92.4`, i.e. $92.40)
- Rejected `rejectedQuotes` (3 cheaper rows, never ranked, each with `rejectionReasons`):
  - Hyperstack PCIe on-demand at $2.70/h (`variant PCIe != SXM`)
  - Hyperstack SXM reserved at $2.72/h (`billing reserved != on-demand`)
  - RunPod Secure PCIe on-demand at $2.89/h (`variant PCIe != SXM`; generated `curated-snapshot` passage)

It is a fixed snapshot checked 2026-12-24, not a live quote — confirm rates on each `sourceUrl` before renting. Use paid `GET /api/quote` for the current sourced comparison.

## curl examples

```bash
BASE=http://localhost:4020

# Health check
curl -s "$BASE/health"

# Free redacted preview
curl -s "$BASE/api/preview"

# Free deterministic replay example (exact passages and snapshot hashes)
curl -s "$BASE/api/replay"

# Unpaid request: returns HTTP 402 and PAYMENT-REQUIRED header
curl -i -s "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"

# Paid retry: PAYMENT_SIGNATURE holds base64-encoded paymentPayload from your x402 client
PAYMENT_SIGNATURE="<base64-payment-payload>"
curl -i -s \
  -H "PAYMENT-SIGNATURE: $PAYMENT_SIGNATURE" \
  "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"

# Public settled receipts, spec, docs, perk status, and accuracy report
curl -s "$BASE/receipts"
curl -s "$BASE/openapi.json"
curl -s "$BASE/docs"
curl -s "$BASE/status"
curl -s "$BASE/api/accuracy"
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
| `FORTYTWO_API_KEY` | unset | No | Fortytwo API key for pass 1 (structured pricing extractor); independent of `ZAI_API_KEY` |
| `ZAI_API_KEY` | unset | No | Z.ai API key for pass 2 (verbatim exception/caveat transcriber); independent of `FORTYTWO_API_KEY` |

Optional: `FORTYTWO_MODEL` overrides the default Fortytwo model ID (`meta-llama/Llama-3.1-8B-Instruct`).

## Perks and provider status

`GET /status` reports configuration status from **environment variable presence only** — it never returns environment values, and it does not probe live endpoints.

| Perk | Env variable | Status when set | Status when unset | Role |
| --- | --- | --- | --- | --- |
| QuickNode | `QUICKNODE_RPC_URL` | `configured` | `public-fallback` (uses public `https://rpc.monad.xyz`) | Monad RPC access; works without a dedicated key via public RPC |
| Alchemy | `ALCHEMY_RPC_URL` | `configured` | `public-fallback` (uses public `https://rpc1.monad.xyz`) | Monad RPC access; works without a dedicated key via public RPC |
| Chainstack | `CHAINSTACK_RPC_URL` | `configured` | `pending-approval` | Optional RPC provider; not required for core quote comparison |
| Fortytwo | `FORTYTWO_API_KEY` | `configured` | `pending-approval` | Pass 1: structured pricing extractor via `https://api.fortytwo.network/v1/chat/completions` |
| Z.ai | `ZAI_API_KEY` | `configured` | `pending-approval` | Pass 2: exception/caveat transcriber (`glm-4.6`) via `https://api.z.ai/api/paas/v4/chat/completions` |

`src/inference.rs` runs **two independent env-gated passes** (`run_inference(source_text)`). Neither pass is a fallback for the other, and pass 2 never sees pass 1 output:

1. **Pass 1 — Fortytwo extractor (`FORTYTWO_API_KEY`, model `FORTYTWO_MODEL` default `meta-llama/Llama-3.1-8B-Instruct`):** returns JSON `{provider, gpu, variant, pricePerHourUsd, unit, billing, sourceSpan}`. Validated strictly: `sourceSpan` must be an exact substring of the input text, `pricePerHourUsd` finite and `> 0`, and `unit`/`billing` non-empty. Invalid output is reported as `error`, never silently repaired.
2. **Pass 2 — Z.ai exception transcriber (`ZAI_API_KEY`, model `glm-4.6`):** its prompt receives only the original source text and returns `{exceptions: [...]}`. Every exception must be an exact substring of the source text, otherwise the pass reports `error`.

Each pass reports its own status: `pending-approval` (key unset; no network call), `configured` (key present, not called), or `ok`/`error` after a call. A failure in one pass never blocks or substitutes for the other. Per-pass calls use an 8-second timeout and fail soft.

## Accuracy

`GET /api/accuracy` (also specified in `/openapi.json`) serves a live report from the human-labeled dataset in `data/labels.json` (embedded at compile time with `include_str!`):

- **Dataset size:** 8 cases transcribed from the curated snapshot `data/quotes.json` (checked 2026-12-24): RunPod Secure/Community, Vast.ai, and Lambda H100 SXM/PCIe on-demand rows. `sourceText` lines are human transcriptions, not live scrapes; `sourceSpan` and every entry in `exceptions` (including the Vast.ai marketplace-median, `$1.73/h` starting-listing, and host-variation caveats) are exact substrings of `sourceText`. `labeledBy` is `"human"`.
- **Deterministic baseline (not model accuracy):** a simple string parser (`baseline_extract` / `baseline_exceptions`, no LLM, no network) provides measurable numbers today without keys. Measured from `cargo test` on this dataset:
  - Per-field exact-match accuracy: `provider` 1.0, `gpu` 1.0, `variant` 1.0, `pricePerHourUsd` 1.0 (tolerance `0.005`), `unit` 1.0, `billing` 1.0, `sourceSpan` 1.0.
  - Overall field accuracy: **1.0**; case exact-match rate: **1.0**.
  - Exception set-overlap precision / recall / F1: **1.0 / 1.0 / 1.0** (micro-averaged over verbatim strings).
  - Because these lines follow a fixed template, 1.0 baseline scores only show the parser matches the transcription format — they say nothing about Fortytwo or Z.ai accuracy.
- **Model accuracy:** **not yet measured** pending perk approval. For Fortytwo and Z.ai, `model` reports `status` (`pending-approval` without a key, `configured` with one), `modelAccuracy: null`, and `reason: "no API key yet; model accuracy not measured"` when the key is absent. Model numbers are never fabricated. Once keys exist, model outputs are scored with the same `score_predictions` function (merge pass 1 `output` with pass 2's `exceptions` per case).

To re-measure the baseline metrics locally (no network or keys required):

```bash
cargo test inference
# or run the server and query GET /api/accuracy
curl -s http://localhost:4020/api/accuracy
```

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
- **Comparability:** Rows are compared only when `variant` and `billing` match the request. Non-comparable rows are excluded from the ranking, returned under `rejectedQuotes` with `rejectionReasons`, and explained in `notes`.
- **Market variance:** Listed prices do not guarantee inventory, regional availability, spot capacity, or identical network/storage terms at deploy time. Vast.ai figures are marketplace medians/typical values and fluctuate.
- **Settlement dependency:** Paid access requires a reachable facilitator and Monad mainnet settlement. Facilitator outages fail closed; RackCite never serves paid data without settlement.
- **File-backed receipts:** Receipts are stored in a local JSON file (`RECEIPTS_FILE`), not a replicated database. Use durable storage in production.
- **Status endpoint scope:** `/status` reflects environment configuration and fallback labels (`public-fallback`, `pending-approval`), not live RPC health checks or proof of third-party approval.
- **Inference passes not wired into quotes:** LLM extraction and exception passes are non-authoritative and currently standalone (`run_inference` is not called by `/api/quote`); quoted prices always come from `compare_quotes`, never from an LLM.

> Receipt storage is single-writer by design: run one RackCite process per RECEIPTS_FILE. The curated quote snapshot is embedded in the binary, so mounting a writable receipts directory never removes fallback pricing.
