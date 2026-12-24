<p align="center">
  <img src="docs/banner.jpg" alt="RackCite — Cheapest H100 Rentals, Every Price Cited · x402 0.02 USDC per query" width="920">
</p>

# RackCite

[![Live](https://img.shields.io/badge/live-rackcite.sieralabs.com-A3E635)](https://rackcite.sieralabs.com)
[![CI](https://img.shields.io/github/actions/workflow/status/rackcite/rackcite/ci.yml?branch=main&label=CI)](https://github.com/rackcite/rackcite/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Rust-2021%20edition-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-brightgreen)](LICENSE)
[![Monad](https://img.shields.io/badge/Monad-Mainnet%20%C2%B7%20Chain%20143-836EF9)](https://monad.xyz/)
[![x402](https://img.shields.io/badge/x402-v2%20exact%20%C2%B7%200.02%20USDC-blue)](https://x402.org/)

**Before an agent rents a GPU, RackCite tells it which comparable quote is cheapest right now — same variant, same billing mode, every row sourced and timestamped — for 0.02 USDC via x402 on Monad mainnet (eip155:143, primary rail) or Base mainnet (eip155:8453, second rail).**

The catalog covers **39 GPU models and 50 variants** (H100, H200, B200, B300, A100, MI300X, MI350X, GH200, RTX 4090/5090, RTX PRO Blackwell, L40S, and more; browse [`GET /api/catalog`](https://rackcite.sieralabs.com/api/catalog)). "Right now" means the latest available sourced rows: live RunPod GraphQL and live Vast.ai verified bundles are attempted per paid request where mapped, and other rows come from gateway evidence or curated snapshots (Lambda, Hyperstack, Shadeform) — always check each row's `checkedAt` before renting.

Live: **[rackcite.sieralabs.com](https://rackcite.sieralabs.com)** ·
[Public console](https://rackcite.sieralabs.com/console) ·
[Account dashboard](https://rackcite.sieralabs.com/dashboard) ·
[Fixing history](https://rackcite.sieralabs.com/fixing) ·
[Free replay](https://rackcite.sieralabs.com/api/replay) · [llms.txt](https://rackcite.sieralabs.com/llms.txt) · [x402 discovery](https://rackcite.sieralabs.com/.well-known/x402) · MCP `POST /mcp` ·
[Docs](https://rackcite.sieralabs.com/docs) ·
[OpenAPI](https://rackcite.sieralabs.com/openapi.json) ·
[Receipts](https://rackcite.sieralabs.com/receipts) ·
Contact: [hello@sieralabs.com](mailto:hello@sieralabs.com)

RackCite is a paid GPU rental quote comparison API (39 catalog GPU models, 50 variants — H100/H200/B200/A100/RTX 4090 and more) plus a premium web UI, built in Rust with [axum](https://github.com/tokio-rs/axum) as a single binary (server-rendered HTML, embedded assets, no frontend build step), settled via [x402](https://x402.org/) on **Monad mainnet** (`eip155:143`).

An agent requests a quote for a specific GPU variant and billing mode, pays **0.02 USDC** through x402, and receives a comparable price comparison. Every quote row carries its own `sourceUrl`, `checkedAt` timestamp, exact `sourcePassage`, and a recomputable SHA-256 `snapshotHash`. Cheaper non-comparable rows (different variant or billing) are never ranked — they appear only in `rejectedQuotes` with reasons. A free limited preview (real cheapest comparable verdict, with other provider prices and source details locked) and a free fixed replay example with full passages and hashes are available without payment.

<p align="center">
  <img src="docs/screenshot-desktop.png" alt="RackCite landing page on desktop: cheapest comparable H100 verdict" width="920">
</p>

<p align="center">
  <img src="docs/screenshot-mobile.png" alt="RackCite landing page on mobile with sticky verdict bar" width="300">
</p>

## Example verdict (free replay snapshot, checked 2026-12-24)

Fixed example — not a live quote. Live/current sourced comparison is the paid `GET /api/quote`.

| Provider | Variant | Billing | $/h | Total 168h | Source |
| --- | --- | --- | ---: | ---: | --- |
| **Hyperstack (cheapest)** | SXM | on-demand | **$3.84** | **$645.12** | [hyperstack.cloud](https://www.hyperstack.cloud/nvidia-h100-sxm) |
| RunPod Secure | SXM | on-demand | $4.39 | $737.52 | [runpod.io](https://www.runpod.io/gpu-models/h100-sxm) |

Hyperstack saves **$92.40** over 168 hours. Rejected as non-comparable: Hyperstack PCIe $2.70/h, Hyperstack SXM reserved $2.72/h, RunPod Secure PCIe $2.89/h. Research-gateway snapshot evidence (refreshed 2026-12-24): Lambda H100 SXM $4.59/GPU·h (per-GPU price from the HGX H100 node row), Vast.ai H100 SXM typical $2.86/h, PCIe typical $2.67/h.

## Web UI

| Page | What it shows |
| --- | --- |
| [`/`](https://rackcite.sieralabs.com/) | Wedge, verdict above the comparable table, live market board ticker/activity/counters/sparkline, rejected rows, gateway evidence, proof strip, how 402 works, curl examples |
| [`/console`](https://rackcite.sieralabs.com/console) | **Public preview console — no login needed.** Real cheapest verdict with other provider prices and source details locked. GPU change loads the new GPU's variants while keeping `hours` and billing; billing is fixed to **On-demand** (spot/reserved still rejected with 400); hours validates inline (`1`–`8760`) with `aria-live` feedback; **Run free preview** swaps the fragment with a visible loading state and reports refreshed vs unchanged results; locked items list, paid-quote panel, live market board |
| [`/dashboard`](https://rackcite.sieralabs.com/dashboard) | **Authenticated account dashboard** (unauthenticated → `303 /login?next=/dashboard`). Email, member since, usage counters (previews, 402 quote challenges, settled paid quotes), API key create (full `rc_live_...` shown once) / list / revoke, GPU watchlist with target price and live cheapest verdict delta, quote history, account-linked receipts (honest empty: no mainnet receipts yet), live market board |
| [`/login`](https://rackcite.sieralabs.com/login), [`/signup`](https://rackcite.sieralabs.com/signup) | Email + password forms with CSRF token, Argon2id hashing, generic login errors, and rate limiting |
| [`/fixing`](https://rackcite.sieralabs.com/fixing) | Hash-chained periodic fixing history: dated rows, truncated `hash`/`prevHash`, H100 SXM sparkline, honest "history begins" note |
| [`/receipts`](https://rackcite.sieralabs.com/receipts) | Mainnet receipts + settlement attempts (honest empty state), labelled testnet-only proof; JSON for API clients |
| [`/docs`](https://rackcite.sieralabs.com/docs) | Full API guide: x402 flow, accounts/CSRF/API keys, endpoints, curl, validation, errors, hashes, freshness, honesty semantics, live feed, fixings, SDKs/MCP; client-side search filters sections and sidebar links together with a persistent Clear button while the query is non-empty, no-results status, and `/` / `Esc` shortcuts |


## Source passages and snapshot hashes

Each row in `quotes` (and in `rejectedQuotes`) from paid `GET /api/quote` and free `GET /api/replay` includes:

- `sourcePassage`: the evidence behind the price.
  - `provider-page` rows carry the verbatim provider passage (e.g. from a curated or replay snapshot).
  - `live-api-field` rows carry the exact API field reference: RunPod GraphQL `gpuTypes[id="NVIDIA H100 80GB HBM3"].securePrice = 4.39` / `...communityPrice = 2.69`, or Vast.ai `offers[id=<id>].dph_total = <4dp> (gpu_name="...", gpu_ram=...MB, num_gpus=1, verified=true, rentable=true; cheapest verified listing, marketplace host varies)`.
  - If a curated row has no stored passage, RackCite synthesizes a deterministic summary (`{provider} {gpu} {variant} {billing}: ${price:.2} per GPU-hour (checked {checked_at}, source {source_url})`) and labels its kind `curated-snapshot` — generated text is never presented as a verbatim provider quote.
- `sourcePassageKind`: `provider-page`, `live-api-field`, or `curated-snapshot`.
- `snapshotHash` and `snapshotHashAlgorithm` (`"sha256"`): lowercase hex SHA-256 of the canonical UTF-8 string below. Anyone can recompute it to verify a quote has not been altered:

```text
provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage
```

Fields are joined with `|` in the exact order above, and `priceCents` is the rounded integer cents of the hourly price (`round(pricePerHourUsd * 100)`). Free `GET /api/preview` returns `limited: true` with the real cheapest comparable verdict and at most one `quotes` row carrying only `provider`, `pricePerHourUsd`, `totalUsd`, `checkedAt`, `sourceType`, and `comparable` — `sourceUrl`, `sourcePassage`, and `snapshotHash` keys are omitted (locked) rather than faked, and no other provider's price is exposed. Paid `GET /api/quote` (0.02 USDC via x402 on `eip155:143` primary or `eip155:8453` second rail) unlocks every sourced row with its full passage and recomputable hash.

Accepted rows also carry `gpu`, `variant`, `billing`, and `comparable: true`. Rows refreshed through the research gateway carry `sourceType: "gateway-evidence"` and include `evidenceId` and `requestId` when the gateway supplied them (in both `quotes` and `rejectedQuotes`). Rows rejected for variant mismatch, billing mismatch, or invalid price (and matching the requested GPU) appear in `rejectedQuotes` with `comparable: false` and a `rejectionReasons` array of strings. Rejected rows are never ranked or mixed into `quotes`, and the human-readable `notes` array still explains rejections.

## How payment works (x402 v2, `exact`)

| Constant | Value |
| --- | --- |
| Networks | `eip155:143` (Monad mainnet, primary) and `eip155:8453` (Base mainnet, second rail) |
| Assets | Monad USDC `0x754704Bc059F8C67012fEd69BC8A327a5aafb603`; Base USDC `0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913` (both 6 decimals) |
| EIP-712 domains | Monad `name: "USDC"`, `version: "2"`; Base `name: "USD Coin"`, `version: "2"` |
| Default price | `20000` atomic units = `0.02 USDC` |
| Default `payTo` | `0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D` |
| Default facilitators | Monad `https://x402-facilitator.molandak.org`; Base keyless `https://facilitator.payai.network` |

1. Unpaid `GET /api/quote` returns HTTP `402` with a `PAYMENT-REQUIRED` header containing base64-encoded JSON (the body carries the same JSON). Each entry in `accepts` specifies `scheme: "exact"`, `network` (`eip155:143` first, `eip155:8453` second), `amount`, `asset`, `payTo`, `maxTimeoutSeconds: 300`, and `extra` (`{ "name": "USDC", "version": "2" }` on Monad; `{ "name": "USD Coin", "version": "2" }` on Base).
2. The client pays and retries with `PAYMENT-SIGNATURE: <base64(paymentPayload)>` (legacy `X-PAYMENT` is accepted as a fallback).
3. The server posts `{ x402Version: 2, paymentPayload, paymentRequirements }` to the facilitator's `/verify` and `/settle` endpoints.
4. On successful settlement, RackCite stores a receipt (`id`, `txHash`, `payer`, `amount`, `network`, `asset`, `resource`, `settledAt`), returns the comparison plus receipt, and sets `PAYMENT-RESPONSE` to base64-encoded settlement JSON.
5. On any facilitator failure or verification failure, the server fails closed with HTTP `402` and no paid quote data.

## Endpoints

| Method | Path | Payment | Description |
| --- | --- | --- | --- |
| `GET` | `/` | Free | Landing page: Three.js GPU-rack hero (lazy, reduced-motion safe), verdict, comparable/rejected tables, gateway evidence |
| `GET` | `/console` | Free | Public preview console rendering the real cheapest comparable verdict with other prices and sources locked (400 with rendered error panel on invalid params) |
| `GET` | `/dashboard` | Session | Authenticated account dashboard; unauthenticated requests redirect `303 /login?next=/dashboard` |
| `GET`, `POST` | `/signup` | Free (CSRF) | Create account with email + password (≥10 chars, Argon2id hash); sets session cookie |
| `GET`, `POST` | `/login` | Free (CSRF) | Log in with generic errors; 10 failed attempts per email+IP / 15 min → `429` (in-memory) |
| `POST` | `/logout` | Session + CSRF | Delete server-side session and clear cookie (GET `/logout` is a safe redirect only) |
| `POST` | `/dashboard/api-keys` | Session + CSRF | Create named API key; full `rc_live_...` shown once on the response page, only SHA-256 stored |
| `POST` | `/dashboard/api-keys/revoke` | Session + CSRF + `confirm=yes` | Revoke an own API key; revoked keys are rejected `401` |
| `POST` | `/dashboard/watchlist` | Session + CSRF | Add GPU + variant (validated against catalog) + target USD/hour > 0 |
| `POST` | `/dashboard/watchlist/remove` | Session + CSRF | Remove an own watchlist item |
| `GET` | `/fixing` | Free | Hash-chained fixing history HTML page |
| `GET` | `/api/fixing` | Free | Latest fixing snapshot + `chainValid` + history metadata |
| `GET` | `/api/fixing/history?limit=` | Free | Dated fixing entries (1..=500, default 50) |
| `GET` | `/api/live/feed` | Free | Live market board JSON (15s polling): real cheapest ticker, counters, real-only activity, fixing summary, H100 SXM sparkline |
| `GET` | `/partials/preview` | Free | HTML fragment of the real limited verdict (cheapest row only), locked items list, and paid panel |
| `GET` | `/health` | Free | Liveness check: `{"ok":true,"service":"rackcite"}` |
| `GET` | `/api/preview` | Free | Limited preview JSON (`limited: true`): real cheapest comparable verdict and cheapest row only; full ranking, other provider prices, and source details locked |
| `GET` | `/api/replay` | Free | Deterministic fixed H100 SXM example with exact passages, hashes, and rejected rows |
| `GET` | `/api/catalog` | Free | GPU catalog JSON `{gpus:[{gpu,variants:[{variant,memoryGb,liveProviders,curatedProviders}]}],count,variantCount,notes}`; `liveProviders` lists live RunPod/Vast.ai mappings, `curatedProviders` lists sourced snapshot providers |
| `GET` | `/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand` | x402 | `402` challenge unpaid; comparison + receipt once settled (any catalog `gpu`/`variant` supported) |
| `GET` | `/receipts` | Free | HTML page for browsers; original `{"receipts":[...]}` JSON for API clients (`?format=json\|html` override, `Vary: Accept`) |
| `GET` | `/api/receipts` | Free | Always JSON `{"receipts":[...]}` |
| `GET` | `/openapi.json` | Free | OpenAPI specification |
| `GET` | `/docs` | Free | HTML API documentation (see also [docs/API.md](docs/API.md)) |
| `GET` | `/status` | Free | Perk, RPC, inference pass, research-gateway snapshot, and additive per-provider freshness status (`perks` keys plus `inference`, `researchGateway`, and `providers`; env presence only for config keys, never secret values; provider counts/dates derived at request time from `data/quotes.json`) |
| `GET` | `/api/accuracy` | Free | Label accuracy report: live deterministic baseline metrics plus model pass status (`modelAccuracy: null` until measured) |
| `POST` | `/admin/refresh-snapshot` | Admin token | Manually refresh Lambda/Vast.ai snapshot rows via the research gateway (fail-soft) |

Quote parameters:

- `gpu` — GPU model from the catalog (default `H100`). Validated against `src/catalog.rs` with case-insensitive, space/hyphen/underscore-normalized matching (`rtx 4090`, `RTX-4090` → `RTX4090`). Invalid GPUs return `400` listing all allowed GPUs.
- `hours` — rental duration in hours, e.g. `168` (one week); integer `1..=8760`.
- `variant` — GPU variant valid for that GPU (`variants_for(gpu)`); only matching variants are compared. Default is the first catalog entry for the GPU: `H100` → `SXM`, `A100` → `PCIe-80GB`, `RTX4090` → `standard`. Mismatches (e.g. `gpu=RTX4090&variant=SXM`) return `400` listing allowed variants for that GPU.
- `billing` — `on-demand` only for now (spot/reserved are rejected with 400 until comparable rows are sourced, so payment never settles for an empty comparison).

### GPU catalog (`GET /api/catalog`, `src/catalog.rs`)

- 39 unique GPUs, 50 `(gpu, variant)` entries with memory GB, optional `runpod_id`, and optional `vast_name` (`"-"`/null = no live mapping for that provider).
- `/api/catalog` returns `{gpus:[{gpu, variants:[{variant, memoryGb, providers}]}], count, variantCount, notes}` where `providers` contains `"RunPod Secure"` and `"RunPod Community"` only when `runpod_id` is present, and `"Vast.ai"` only when `vast_name` is present.
- **Live RunPod GraphQL** (`gpuTypes { id secureCloud communityCloud securePrice communityPrice }`, 5s timeout): emits `RunPod Secure` only if `secureCloud == true && securePrice > 0`, and `RunPod Community` only if `communityCloud == true && communityPrice > 0` — placeholder prices on unavailable clouds are never emitted.
- **Live Vast.ai bundles API** (`GET https://console.vast.ai/api/v0/bundles/?q=<urlencoded json>`, no API key, 5s timeout): queries `verified=true`, `rentable=true`, `num_gpus=1`, exact `gpu_name`, ordered by `dph_total` ascending. Offers are filtered to `gpu_ram` (MB) within **92%..108%** of `memory_gb * 1024` (rejects modded 48GB RTX 4090s and 80GB offers for 40GB variants); the cheapest passing offer wins with full `f64` `dph_total` (output rounded to cents, exact 4dp in `sourcePassage`). This is the cheapest verified marketplace listing at check time (host varies), not a typical rate.
- **Lambda curated snapshots** in `data/quotes.json` (`https://lambda.com/pricing`, `sourceType: curated`, `sourcePassageKind: provider-page`): H100 SXM $4.89 / PCIe $3.79 plus 1x GPU rows checked `2026-12-24T13:50:00Z` — B200 SXM $7.99, GH200 standard $2.59, A100 SXM-40GB $1.99, A100 PCIe-40GB $1.99, A10 standard $1.29, RTXA6000 standard $1.09, QuadroRTX6000 standard $0.69.
- **Hyperstack curated snapshots** in `data/quotes.json` (`https://www.hyperstack.cloud/gpu-pricing` and per-GPU pages, `sourceType: curated`, `sourcePassageKind: provider-page`): direct-provider 1x on-demand per-GPU USD/hour rows (checked `2026-12-24T20:06:59Z`) for H100 SXM $3.84, H100 PCIe $2.70, H200 SXM $5.00, A100 SXM-80GB $1.75, A100 PCIe-80GB $1.40, L40 $1.00, RTXA4000 $0.15, RTXA6000 $0.50, RTXPRO6000 Server-96GB $2.10, each with a verbatim provider-page passage and its own `sourceUrl`. No live API fetch.
- **Shadeform curated snapshots** in `data/quotes.json` (`https://api.shadeform.ai/v1/instances/types`, `sourceType: curated`, `sourcePassageKind: live-api-field`): cheapest available `on_demand` 1x GPU instance type per exact catalog variant (checked `2026-12-24T20:07:07Z`), 15 variants including GH200 standard $2.29, A10 standard $1.29, A100 SXM-40GB $1.36, A100 SXM-80GB $1.43, A100 PCIe-80GB $1.40, A40 $1.86, H100 PCIe $3.13, H200 SXM $7.26, L4 $0.95, L40 $0.89, L40S $0.98, RTX4090 $0.60, RTX6000Ada $0.74, RTXA4000 $0.15, RTXA6000 $0.53. `hourly_price` is in cents/hr and reflects the underlying cloud's price plus marketplace terms; passages record cloud, instance type, `configuration.num_gpus = 1`, GPU type, VRAM, interconnect, and availability. Multi-GPU node prices are never divided. No request-time live fetch.
- Live rows overlay curated/gateway rows only when `provider + gpu + variant + billing` match. Variants with neither `runpod_id` nor `vast_name` (`GH200 standard`, `A10 standard`, `A100 PCIe-40GB`) are curated-only (Lambda, plus Shadeform for GH200 standard and A10 standard); variants with no sourced row return an empty `quotes` array (`cheapestProvider: null`), never an invented price. Prices are never invented.
- **Provider freshness:** `GET /status` includes an additive `providers` object with per-provider `sourceType` (`live-api` when a request-time live fetch exists, else `curated`), `liveFetch`, `rowCount`, `curatedRowCount`, `variantCount`, `newestCheckedAt`, `oldestCheckedAt`, `labelledCuratedCount` (curated rows older than 7 days still included and labelled), `excludedCount` (rows excluded by the freshness SLA), and `freshnessState`, derived at request time from `data/quotes.json` and catalog mappings — never hardcoded. The same table is rendered on `/`, `/docs#freshness`, and `/accuracy`; per-provider verdict accuracy (counts with n, never inferred from fixing data) is in `/api/verdict-accuracy` `byProvider` and on `/accuracy`.
- **New-provider sourcing notes (checked 2026-12-24):** Hyperstack and Shadeform were added with exact 1x on-demand variant rows. Rejected candidates: CoreWeave and Crusoe (no unambiguous 1x on-demand per-GPU price table reachable/parsed); Nebius (no exact variant/price table reachable); FluidStack (HTTP 429 rate-limited); TensorDock (redirects to Lightning AI with no reachable pricing table).

### Free limited preview (`GET /api/preview`)

`GET /api/preview` runs the exact same comparison engine as paid `GET /api/quote` (`compare_quotes`: live RunPod/Vast.ai where mapped plus curated/gateway overlay, comparable-only ranking) and projects the result into a limited view:

- `limited: true`, `redacted: false`, plus the requested `gpu`, `variant`, `hours`, `billing` and `generatedAt`.
- `verdict` from the real cheapest comparable row (`quotes[0]`): `cheapestProvider`, `pricePerHourUsd`, `totalUsd`, `savingsVsMostExpensiveUsd` (from the comparison's best-vs-highest comparable savings), `quoteCount` (comparable quotes checked), `rejectedCount` (non-comparable rows rejected), `checkedAt`, and `sourceType`. Top-level `cheapestProvider` and `savingsVsMostExpensiveUsd` mirror the same values for compatibility.
- `quotes` contains **only** that cheapest row (an empty array when none) and only the fields `provider`, `pricePerHourUsd`, `totalUsd`, `checkedAt`, `sourceType`, `comparable`. `sourceUrl`, `sourcePassage`, `sourcePassageKind`, `snapshotHash`, `snapshotHashAlgorithm`, `evidenceId`, and `requestId` keys are never emitted.
- `locked` lists exactly: `"full ranking"`, `"other provider prices"`, `"sourceUrl"`, `"sourcePassage"`, `"snapshotHash"`, `"rejectedQuotes detail"`.
- `notes` are honest preview notes (never the full comparison's `notes`, which can mention other providers and prices).
- When no comparable quote is found, the verdict price/provider/timestamp fields are `null`, `quoteCount` is `0`, `quotes` is empty, and the note states honestly that nothing was invented.

Full ranking, other provider prices, source URLs, passages, and snapshot hashes are unlocked by paid `GET /api/quote` for **0.02 USDC** (`20000` atomic units) via x402 v2 on Monad `eip155:143` (primary) or Base `eip155:8453` (second rail). Free `GET /api/replay` remains a fixed example with exact passages and hashes.

### Free replay example (`GET /api/replay`)

RackCite tells you which comparable H100 rental is cheapest and cites the exact source passage behind every price.

Hyperstack wins: $645.12 for 168 hours of H100 SXM on-demand, $92.40 less than RunPod Secure at $737.52.

Proof links (also returned in the response's `proof` field):

- Live replay (free, no payment): https://rackcite.sieralabs.com/api/replay
- Mainnet quote challenge: https://rackcite.sieralabs.com/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand — unpaid GET returns the live HTTP 402 x402 challenge on Monad mainnet (`eip155:143`, primary) or Base mainnet (`eip155:8453`, second rail) for 0.02 USDC. No mainnet payment or settlement is claimed.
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

## Accounts, dashboard, and API keys

- **Passwords:** validated for email shape and length ≥10 characters, hashed with Argon2id. Plaintext passwords are never stored or logged. Unknown-email logins run a dummy Argon2 verify so timing/cost stays constant-ish.
- **Sessions:** `rackcite_session` cookie (`HttpOnly`, `SameSite=Lax`, `Path=/`, 7-day `Max-Age`, `Secure` only when the request is HTTPS via `X-Forwarded-Proto`). Only the SHA-256 hash of the random 32-byte token is persisted; expired sessions are rejected and pruned. Logout deletes the session server-side.
- **CSRF:** every POST form (`/login`, `/signup`, `/logout`, dashboard actions) requires `_csrf`. Authenticated forms use the token bound to the session; anonymous forms use a double-submit `rackcite_csrf` cookie (HttpOnly) plus hidden field, compared in constant time. Missing/bad token → `403`.
- **Rate limiting (in-memory, per instance):** login allows 10 failed attempts per email+IP per 15 minutes, then `429` with a generic message and `Retry-After`; signup allows 20 attempts per IP per hour. The first `X-Forwarded-For` hop is trusted only when the socket peer is a private/loopback proxy (e.g. Traefik on the same host or Docker network); direct public peers use their socket IP, so clients cannot pick a fresh limiter key. The counters reset on restart and are not shared across replicas.
- **Storage:** `ACCOUNT_STORE_FILE` (default `data/accounts.json`, i.e. `/app/data/accounts.json` in Docker), written atomically (temp file + rename) with best-effort `0600` permissions on Unix. Stores users, sessions (token hashes), API keys (hashes + display prefix/name), usage counters, quote history (capped per user), watchlist, and receipt ownership links. No plaintext password, session token, or API key is stored at rest. An existing unreadable or malformed store fails startup instead of silently becoming empty, so the corrupt file is preserved and never overwritten with empty state; mutations roll back in memory when persistence fails, and login/logout report failure rather than claiming success if a session cannot be persisted or revoked.
- **API key authentication (optional):** send `X-API-Key: rc_live_...` or `Authorization: Bearer rc_live_...` on `GET /api/preview` and `GET /api/quote`. A valid key attributes usage, quote history, and settled receipts to the account; a presented invalid/revoked key returns `401 {"error":"invalid_api_key"}`. A key **never** bypasses x402 payment on `/api/quote`. Public preview without login or key still works.
- **Dashboard watchlist:** validates GPU and variant against the catalog (the variant field defaults to the selected GPU's catalog default, H100 → SXM) and target price >= 0.01 USD/hour (values that round to zero are rejected). Current cheapest and delta come from the real comparison engine; when no comparable quote exists it says so honestly.

## Pricing and price-alert waitlist (`/pricing`, `POST /api/waitlist`)

- `/pricing` lists only what exists: free limited preview, full cited verdict at 0.02 USDC per call via x402 (pay-per-call, no subscription, no checkout), and price alerts as a waitlist (not live yet). CTAs point to the free preview console, x402 docs, and the waitlist form only.
- `POST /api/waitlist` accepts JSON or form-encoded `email` plus `intent=price_alert` (default) and optional `gpu`/`variant`/`provider` context. Server-side email validation uses the same rules as signup. Per-IP rate limit: 5 requests per 10 minutes (`429` with `Retry-After: 60`). Duplicate email+context returns `200 {ok:true, alreadyRegistered:true}` without appending.
- Records are append-only JSONL lines in `WAITLIST_FILE` (default `data/waitlist.jsonl` inside the data volume), created with mode `0600`. Emails are never logged and there is no GET listing endpoint (`GET /api/waitlist` is 405). The dashboard watchlist exposes the same form with `gpu`/`variant` context, with honest copy that alerts are not live yet.
- PostHog: the deployment environment has no `POSTHOG_API_KEY`; `/status` reports `pending-key` and `analytics::capture` is a no-op. Pageview (`pricing_view`) and waitlist (`waitlist_join`, no email/PII) events are wired and will only be sent if the env placeholder is configured.

## 402 Index domain verification

`GET /.well-known/402index-verify.txt` returns the public 402 Index domain-claim verification hash as the entire `text/plain` body (default is the real hash from the domain claim; `402INDEX_VERIFY_HASH` can override it). Only the hash is served or committed — the raw verification token is never stored, logged, or reported. Unknown `/.well-known/*` paths still return `404 not_found`.

## Verdict accuracy (`/accuracy`, `/api/verdict-accuracy`)

- Distinct from `/api/accuracy` (inference parser/model accuracy). This log measures whether the quoted cheapest verdict still holds later.
- A periodic job (every `VERDICT_ACCURACY_INTERVAL_SECS`, default 3600, minimum clamp 60) snapshots the quoted cheapest comparable verdict for all 50 catalog variants at 168h on-demand (gpu, variant, billing, provider, price, timestamp, sourceType, freshness) and later rechecks the same queries, recording whether the same provider is still cheapest at the same price (`stillHolds`) and the price delta (`recheckPrice - quotedPrice`). Variants with no comparable quote at snapshot time are simply not snapshotted (never invented). Comparisons reuse the shared 60s quote cache / fixing sweep keys so upstream load is not doubled.
- Earlier history covers only H100 SXM on-demand 168h and remains valid and counted; the first full-catalog snapshot time is derived from stored records as `scope.firstFullScopeAt` (null until a non-legacy snapshot exists). No history is backfilled.
- Records are append-only, SHA-256 hash-chained (`prevHash` + canonical record), persisted atomically to `VERDICT_ACCURACY_FILE` (default `data/verdict-accuracy.json`), up to 4000 entries (~40 hours at 50 variants/hour, ~3.6MB max measured at ~900 bytes/record). One batch write per cycle.
- History starts from zero: no backfill and no fabricated entries. `/accuracy` and `/api/verdict-accuracy` return an honest empty state with `accuracy: null` until the first real snapshot/recheck pair exists. Counts and accuracy are computed only from logged records. Additive fields: `pendingSnapshotCount`, `resolvedSnapshotCount`, `scope`, `byVariant[]` (50 variants, zeros when no records), `byProvider[]` (providers with records; `accuracy: null` and `insufficientSample: true` when n=0), `smallSample` (n<5). Every percentage is shown with n; per-provider accuracy counts only logged snapshot/recheck pairs where that provider was the quoted cheapest and is never inferred from fixing data.

## Live market board (`GET /api/live/feed`)

Returns `{generatedAt, pollIntervalSecs, ticker[], counters{catalogModels, catalogVariants, comparableQuotes, providers, rejected}, activity[], fixing, fixingAvailable, fixingError, fixingSparkline, notes}`:

- `ticker[]`: real cheapest comparable verdict per top variant (H100 SXM, H200 SXM, B200 SXM, A100 PCIe-80GB, RTX4090 standard, RTX5090 standard) with `gpu`, `variant`, `provider`, `pricePerHourUsd`, `total168h`, `checkedAt`, and `deltaVsPrevFixingPct` (nullable — null until a prior fixing exists for that variant). Nothing is invented; variants without a comparable quote are omitted.
- `fixingAvailable` / `fixingError`: a fixing store read failure is reported as `fixingAvailable: false` with `fixingError`, distinct from an empty history (`fixingAvailable: true`, `fixing: null`); `/fixing` and the MCP fixing tool return the same unavailable error state.
- `activity[]`: real recent events only — `preview`, `quote-challenge`, `receipt` (persisted settled receipts), and `fixing` (persisted fixing snapshots, published once per fixing). Entries carry kind, gpu/variant when relevant, and timestamp; **no email, IP, user id, or key prefix**. Empty array when nothing has happened.
- Clients poll every 15 seconds while the tab is visible and the board is on screen (IntersectionObserver) rather than using SSE, so proxies such as Traefik never hold idle streaming connections. Comparison results are cached up to 60 seconds so polling and multiple viewers do not hammer RunPod/Vast.ai.
- Landing, console, and dashboard include the ticker tape (pauses on hover/focus, offscreen/hidden, and disabled under `prefers-reduced-motion`), ticking clock and age counters, count-up counters, delta chips, sparkline SVG, and activity feed. The Three.js landing hero listens for the `rackcite:feed-tick` custom event and briefly pulses its lights unless reduced motion is requested.

## Fixing history (`/fixing`, `/api/fixing`, `/api/fixing/history`)

- On startup and every `FIXING_INTERVAL_SECS` (default 3600, minimum clamp 60), the server snapshots the real cheapest comparable quote for every catalog variant (all 50 attempted; variants with no comparable quote at fixing time are absent from that entry and are never invented or carried forward) into `FIXING_FILE` (default `data/fixing.json`). Full-catalog fixings began with the first snapshot recorded after the full-catalog release; earlier entries cover the 6 top variants only, and the exact first full-catalog entry time is derived from stored entries as `scope.firstFullScopeEntryAt` on `/api/fixing` and `/api/fixing/history`. Empty snapshots are never written. If the latest stored entry is newer than the interval, no duplicate is appended. API responses add derived `variantCount`, `catalogVariantCount`, `absentVariantCount`, `fullScope` per entry and a `scope` summary; stored fields and hash semantics are unchanged so legacy entries verify identically. Entries beyond the 500-entry sliding-window cap are dropped oldest-first; retained entries still verify internally.
- Each entry is `{id, recordedAt, rows[], prevHash, hash}` where `hash = sha256(prevHash + canonicalRows + recordedAt)`, `prevHash` is the previous entry's hash (64 zeros for genesis), and `canonicalRows` sorts rows by gpu/variant/provider and joins `gpu|variant|provider|priceCents|totalCents|checkedAt` with `;`. Up to 500 entries are kept as a sliding window; writes are atomic (temp + rename).
- **History begins at the first recorded fixing.** An empty snapshot on startup is skipped and does not prevent a later non-empty snapshot from starting history. Earlier market history is never backfilled or invented. If the fixing file cannot be read, `/fixing` returns an explicit unavailable error page (not an empty history). `GET /api/fixing` returns the latest entry and `chainValid`; `GET /api/fixing/history?limit=` returns dated entries; `/fixing` shows the table, truncated hashes, and H100 SXM sparkline.

## SDK clients and MCP

- **TypeScript:** [`clients/typescript`](clients/typescript) — typed, dependency-free client (`catalog`, `preview`, `replay`, `fixing`, `fixingHistory`, `liveFeed`, `quoteChallenge`, `mcp`). `quoteChallenge()` parses the unpaid HTTP 402 challenge; payment is performed with an x402 client of your choice. Typechecked/built with `tsc`.
  ```bash
  npm install rackcite
  ```
- **Python:** [`clients/python`](clients/python) — stdlib-only (`urllib.request`) client with the same methods plus unit tests (`python3 -m unittest`).
  ```bash
  pip install rackcite
  ```
- **MCP (`POST /mcp`):** JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` with `gpu_catalog`, `preview_verdict`, `replay_example`, `quote_challenge`, `rackcite_fixing`, and `rackcite_live`. `GET /mcp` returns endpoint info (or `405` for `Accept: text/event-stream`).

## curl examples

```bash
BASE=http://localhost:4020

# Health check
curl -s "$BASE/health"

# Free limited preview (real cheapest verdict; other prices and sources locked)
curl -s "$BASE/api/preview"

# Free deterministic replay example (exact passages and snapshot hashes)
curl -s "$BASE/api/replay"

# GPU catalog and a non-H100 limited preview
curl -s "$BASE/api/catalog"
curl -s "$BASE/api/preview?gpu=A100&hours=24&variant=SXM-80GB"

# Unpaid request: returns HTTP 402 and PAYMENT-REQUIRED header
curl -i -s "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"

# Paid retry: PAYMENT_SIGNATURE holds base64-encoded paymentPayload from your x402 client
PAYMENT_SIGNATURE="<base64-payment-payload>"
curl -i -s \
  -H "PAYMENT-SIGNATURE: $PAYMENT_SIGNATURE" \
  "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"

# Receipts (curl gets JSON; browsers get the HTML page), spec, docs, status, accuracy
curl -s "$BASE/receipts"
curl -s "$BASE/api/receipts"
curl -s "$BASE/openapi.json"
curl -s "$BASE/docs"
curl -s "$BASE/status"
curl -s "$BASE/api/accuracy"

# Public console (no login), live feed, fixing history
curl -s "$BASE/console" > /dev/null
curl -s "$BASE/api/live/feed"
curl -s "$BASE/api/fixing"
curl -s "$BASE/api/fixing/history?limit=5"
```

## x402 two rails: Monad primary, Base second

- Unpaid `GET /api/quote` returns HTTP 402 with exactly two `accepts` entries: Monad mainnet `eip155:143` first (primary, existing rail) and Base mainnet `eip155:8453` second. Both use scheme `exact`, amount `20000` atomic (0.02 USDC), and the same EVM `payTo`.
- Monad USDC asset `0x754704Bc059F8C67012fEd69BC8A327a5aafb603`, EIP-712 domain `name: "USDC"`, `version: "2"`.
- Base USDC asset `0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913` (verified on-chain via `mainnet.base.org` `name()` = "USD Coin", `version()` = "2", `symbol()` = "USDC", `decimals()` = 6), EIP-712 domain `name: "USD Coin"`, `version: "2"`.
- Per-network facilitator routing (`FACILITATOR_URL` for Monad, `FACILITATOR_URL_BASE` for Base). The default Base facilitator is keyless and its `/supported` endpoint lists `x402Version: 2, scheme: exact, network: eip155:8453`.
- The quote handler routes by the payment payload's network, requires `x402Version: 2` plus a well-typed `accepted` object and exact authorization (string fields, matching Base EIP-712 `name: "USD Coin"`/`version: "2"` when supplied), validates network/scheme/asset/amount/payTo before any facilitator call, and fails closed on mismatch, unsupported network, facilitator error, or timeout on either rail. `PAYMENT-SIGNATURE` is the v2 request header; legacy `X-PAYMENT` is accepted as a fallback.
- Receipts record the settled `network` and `txHash` (plus `asset` and network-scoped `idempotencyKey`). The replay/idempotency key is reserved atomically before `/settle`: a settled or in-flight duplicate on the same network returns `409 payment_replay_detected` (with accurate `settlementAttempted`/`charged`/`status`) and never triggers a second settlement; the same signature shape on the other rail is a distinct key.
- A definitive clean settle failure releases the reservation so the same payload can retry. A `settlement_pending` response, timeout, or 5xx keeps a `settlement_pending:<id>`/`settlement_unknown:<id>` record; retrying the identical payload re-submits the identical body (PayAI settle is idempotent per signed payload) directly to `/settle` without a second `/verify` (the original attempt already verified, and re-verifying can fail once the authorization nonce is consumed), reconciling instead of returning a false 409; the record is updated in place to `settled` on success.
- Facilitator calls use `FACILITATOR_TIMEOUT_SECS` (default `120`, giving headroom above PayAI's documented 100s `/settle` response budget while staying below the advertised 300s `maxTimeoutSeconds`), and 402 responses carry `Cache-Control: no-store`. `PAYMENT-RESPONSE` always decodes with the selected `network` (added as fallback when the facilitator omits it).
- No settled Base payment is claimed until one is actually recorded on `/receipts`.

## Configuration

All configuration is via environment variables. Never commit API keys or RPC URLs containing credentials.

| Variable | Default | Required | Purpose |
| --- | --- | --- | --- |
| `PORT` | `4020` | No | HTTP listen port |
| `PAY_TO` | `0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D` | No | USDC recipient address |
| `FACILITATOR_URL` | `https://x402-facilitator.molandak.org` | No | x402 facilitator base URL for Monad eip155:143 (primary rail) |
| `FACILITATOR_URL_BASE` | `https://facilitator.payai.network` | No | x402 facilitator base URL for Base eip155:8453 (second rail; keyless, lists eip155:8453 exact in /supported) |
| `FACILITATOR_TIMEOUT_SECS` | `120` | No | Per-call verify/settle HTTP timeout in seconds (headroom above PayAI's 100s settle budget, bounded below maxTimeoutSeconds 300) |
| `PRICE_ATOMIC` | `20000` | No | Price in USDC atomic units (6 decimals) |
| `RECEIPTS_FILE` | `data/receipts.json` | No | JSON file used to persist settled receipts |
| `ACCOUNT_STORE_FILE` | `data/accounts.json` | No | JSON file for accounts, sessions (hashed tokens), API keys (hashed), watchlist, usage history |
| `FIXING_FILE` | `data/fixing.json` | No | JSON file for hash-chained fixing snapshots |
| `FIXING_INTERVAL_SECS` | `3600` | No | Fixing snapshot interval in seconds (minimum clamp 60) |
| `WAITLIST_FILE` | `data/waitlist.jsonl` | No | Append-only price-alert waitlist JSONL (mode 0600; never publicly listed) |
| `402INDEX_VERIFY_HASH` | built-in public hash | No | Optional override for the 402 Index domain-claim verification hash served at `/.well-known/402index-verify.txt` (hash only; never the raw verification token) |
| `VERDICT_ACCURACY_FILE` | `data/verdict-accuracy.json` | No | Hash-chained verdict-accuracy log (starts from zero, no backfill) |
| `VERDICT_ACCURACY_INTERVAL_SECS` | `3600` | No | Snapshot/recheck interval in seconds (minimum clamp 60) |
| `QUICKNODE_RPC_URL` | unset (falls back to public RPC) | No | Dedicated QuickNode Monad RPC endpoint |
| `ALCHEMY_RPC_URL` | unset (falls back to public RPC) | No | Dedicated Alchemy Monad RPC endpoint |
| `CHAINSTACK_RPC_URL` | unset | No | Chainstack RPC endpoint (pending-approval perk) |
| `FORTYTWO_API_KEY` | unset | No | Fortytwo API key for pass 1 (structured pricing extractor); independent of `ZAI_API_KEY` |
| `ZAI_API_KEY` | unset | No | Z.ai API key for pass 2 (verbatim exception/caveat transcriber); independent of `FORTYTWO_API_KEY` |
| `FORTYTWO_MODEL` | `meta-llama/Llama-3.1-8B-Instruct` | No | Fortytwo model ID override |
| `INFERENCE_API_KEY` | unset | No | OpenAI-compatible inference provider key; runs both passes independently (no key → `pending-approval`, no network) |
| `INFERENCE_BASE_URL` | `https://api.hub.sybil.com/v1` | No | Inference provider base URL |
| `INFERENCE_MODEL` | `deepseek-ai/DeepSeek-V4.1-Flash-1214` | No | Inference provider model ID |
| `INFERENCE_PROVIDER` | `sybil` | No | Inference provider label reported in status/results |
| `POSTHOG_API_KEY` | unset (analytics no-op, `pending-key`) | No | PostHog server-side analytics key placeholder; current deployment has no PostHog key, so no analytics events are sent |
| `POSTHOG_HOST` | `https://us.i.posthog.com` | No | PostHog host override |
| `RESEARCH_GATEWAY_URL` / `RESEARCH_GATEWAY_KEY` / `RESEARCH_GATEWAY_KEY_FILE` | see Snapshot refresh | No | Research-gateway snapshot refresh |
| `SNAPSHOT_REFRESH_INTERVAL_SECS` / `SNAPSHOT_FILE` / `SNAPSHOT_ADMIN_TOKEN` | see Snapshot refresh | No | Snapshot persistence and admin trigger |

Variable names only above — never commit values. `/status` reports presence labels, never secret values.

## Snapshot refresh (research gateway)

RackCite can refresh selected non-RunPod rows through a research gateway (`POST {RESEARCH_GATEWAY_URL}/v1/research/fetch`, authenticated with `Authorization: Bearer <key>` and `User-Agent: rackcite/0.1`) and persist them to a local JSON snapshot file. Refreshed rows overlay curated rows in quote comparisons when `provider` + `gpu` + `variant` + `billing` match (case-insensitive). Live RunPod GraphQL and live Vast.ai listings then overlay on the same `provider` + `gpu` + `variant` + `billing` key.

### Environment variables

API keys and admin tokens are never logged or exposed in `/status`; `gatewayUrl` and `refreshIntervalSecs` ARE public in `/status`. Only variable names and defaults are listed below.

| Variable | Default / behavior |
| --- | --- |
| `RESEARCH_GATEWAY_URL` | Base URL of the research gateway (trailing slashes trimmed). |
| `RESEARCH_GATEWAY_KEY` | Direct gateway API key (takes precedence over the key file). |
| `RESEARCH_GATEWAY_KEY_FILE` | Path to a mode-`600` key file: either a raw key, or `name=value` lines (prefers `sekar=...` when present, otherwise the first `name=value` entry). Missing/unreadable files are treated as unconfigured. |
| `SNAPSHOT_REFRESH_INTERVAL_SECS` | Periodic refresh interval (default 21600, i.e. 6 hours). `0` disables the background loop. When enabled and configured, a first refresh runs about 5 seconds after startup. |
| `SNAPSHOT_FILE` | Path to the persisted snapshot JSON (default `data/snapshot.json`, `{updatedAt, rows, attempts}`). |
| `SNAPSHOT_ADMIN_TOKEN` | Token required to call `POST /admin/refresh-snapshot`. If unset, that endpoint returns `503 {"error":"admin_not_configured"}`. |

### Sources and evidence semantics

- **Lambda SXM:** scraped from `https://lambda.com/pricing` via the gateway — only the `## Instances pricing` table row containing `HGX H100` (cluster prices above it are ignored), validated to `0.5..=15.0` USD/h. Its `sourcePassage` is the exact matched table row line (trimmed) with `sourcePassageKind: "provider-page"`.
- **Vast.ai SXM and PCIe typical rates:** sourced from `https://aliteq.com/vast-ai-pricing` via the gateway. SXM typical comes from the prose `typical $Y` (its `sourcePassage` is that exact trimmed prose line); PCIe typical is taken from the `Typical` column (4th cell, index 3) of the `[H100 PCIE]` table row **only** when that cell is a `$`-price and the SXM table row's `Typical` cell agrees with the prose typical within `0.005` (never falls back to spot prices; PCIe `sourcePassage` is that exact trimmed table row line). Both carry `sourcePassageKind: "provider-page"`.
- Refreshed quote rows carry `sourceType: "gateway-evidence"`, `sourceUrl`, `checkedAt` (the gateway's `fetched_at` converted to UTC RFC3339, i.e. when content was actually pulled), `sourcePassage`, `sourcePassageKind`, and `evidenceId` / `requestId` from the gateway response (omitted from comparison output if the gateway omitted them); comparison output also includes `snapshotHash` and `snapshotHashAlgorithm` on quote rows.
- Refresh attempt records (`RefreshAttempt`) in `/admin/refresh-snapshot` `attempts` and public `/status` `researchGateway.attempts` (latest attempt per provider) contain `provider`, `ok`, `evidenceId`, `requestId`, `checkedAt`, `sourceUrl`, and optional `error` (omitted when absent; `evidenceId` and `requestId` are `null` when missing). Attempts do **not** have `sourceType`, `sourcePassage`, `sourcePassageKind`, or `snapshotHash` — those belong to quote rows. The API key and admin token are never included.

### Fail-soft behavior

- Without a gateway key, periodic refresh does not run and `refresh_once` records `error: "gateway_not_configured"` without making network calls.
- Lambda and Vast.ai sources are fetched and parsed independently (30-second timeout per fetch). A fetch error, non-2xx gateway status, or parse/validation failure keeps the previous good snapshot row (or the curated row if none exists) and records the error string per attempt.
- Missing or corrupt snapshot files load as an empty snapshot without panicking. Snapshot writes are atomic (temp file in the same directory plus rename) and mutex-serialized.
- `POST /admin/refresh-snapshot` returns HTTP `200` with `{ok, updatedRows, attempts}` even when the gateway is down (`ok: false` on failed attempts). `ok` on the report is true when at least one row was refreshed. Public `/status` includes `researchGateway` with `configured`, `gatewayUrl`, `refreshIntervalSecs`, `snapshotFileRows`, `lastUpdatedAt`, and latest `attempts`.

### Manual trigger

```bash
# Requires SNAPSHOT_ADMIN_TOKEN to be set on the server (otherwise 503).
# Header x-admin-token or "Authorization: Bearer <token>" is accepted.
curl -s -X POST http://localhost:4020/admin/refresh-snapshot \
  -H "x-admin-token: <your-admin-token>"

curl -s http://localhost:4020/status
```

### Honest limits

- **Lambda PCIe stays curated:** Lambda's official Instances pricing page currently lists only HGX H100 (SXM), so Lambda PCIe remains the curated snapshot row.
- **Vast.ai typical via Aliteq evidence:** refreshed Vast.ai figures are typical on-demand rates reported by Aliteq evidence, not live host-by-host quotes; marketplace prices still vary by host, location, and reliability.
- **Official Vast.ai page is not a refresh source:** `https://vast.ai/pricing` is a JavaScript-rendered page whose fetched markdown has no parseable H100 prices, so it is never used as a refresh source.
- Gateway-evidence rows are snapshots pulled at `checkedAt` (evidence-backed, not guaranteed current inventory) and are only refreshed when the background job or an authenticated manual trigger runs.

## Perks and provider status

`GET /status` preserves the perk keys below and adds `inference` (two-pass configuration status) and `researchGateway` (gateway configuration and persisted snapshot/attempt summary). Perk and inference fields use **environment variable presence only** — never returning secret values or probing live endpoints.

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

Both passes can also run through an OpenAI-compatible inference provider, independently of each other and with the same prompts (`INFERENCE_API_KEY`, `INFERENCE_BASE_URL` default `https://api.hub.sybil.com/v1`, `INFERENCE_MODEL` default `deepseek-ai/DeepSeek-V4.1-Flash-1214`, `INFERENCE_PROVIDER` default `sybil`). `run_inference` returns `fortytwo`, `zai`, and `inference: {provider, model, extractor, exceptionTranscriber}`. Without `INFERENCE_API_KEY` both inference passes report `pending-approval` and make zero network calls.

Each pass reports its own status: `pending-approval` (key unset; no network call), `configured` (key present, not called), or `ok`/`error` after a call. A failure in one pass never blocks or substitutes for the other. Fortytwo/Z.ai calls use an 8-second timeout; the inference provider uses a 30-second timeout, and all passes fail soft.

## Accuracy

`GET /api/accuracy` (also specified in `/openapi.json`) serves a live report from the human-labeled dataset in `data/labels.json` (embedded at compile time with `include_str!`):

- **Dataset size:** 8 cases transcribed from the curated snapshot `data/quotes.json` (checked 2026-12-24): RunPod Secure/Community, Vast.ai, and Lambda H100 SXM/PCIe on-demand rows. `sourceText` lines are human transcriptions, not live scrapes; `sourceSpan` and every entry in `exceptions` (including the Vast.ai marketplace-median, starting-listing, and host-variation caveats from the curated label transcription) are exact substrings of `sourceText`. `labeledBy` is `"human"`.
- **Deterministic baseline (not model accuracy):** a simple string parser (`baseline_extract` / `baseline_exceptions`, no LLM, no network) provides measurable numbers today without keys. Measured from `cargo test` on this dataset:
  - Per-field exact-match accuracy: `provider` 1.0, `gpu` 1.0, `variant` 1.0, `pricePerHourUsd` 1.0 (tolerance `0.005`), `unit` 1.0, `billing` 1.0, `sourceSpan` 1.0.
  - Overall field accuracy: **1.0**; case exact-match rate: **1.0**.
  - Exception set-overlap precision / recall / F1: **1.0 / 1.0 / 1.0** (micro-averaged over verbatim strings).
  - Because these lines follow a fixed template, 1.0 baseline scores only show the parser matches the transcription format — they say nothing about Fortytwo or Z.ai accuracy.
- **Model accuracy:** **not yet measured** pending approval/measurement. For Fortytwo and Z.ai, `model` reports `status` (`pending-approval` without a key, `configured` with one), `modelAccuracy: null`, and `reason: "no API key yet; model accuracy not measured"` when the key is absent. The env-gated OpenAI-compatible inference provider has its own `model.inference` entry backed by the embedded `data/model-accuracy.json`: `modelAccuracy` stays `null` with an honest reason while that file says `not-measured`, and exposes the full metrics object (plus `measuredAtUtc`/`model`/`provider`) only after `scripts/measure-inference.py` scores real outputs into it (requiring `INFERENCE_API_KEY`; `--dry-run` prints the plan without network). Model numbers are never fabricated. Once keys exist, model outputs are scored with the same `score_predictions` function (merge pass 1 `output` with pass 2's `exceptions` per case).

To re-measure the baseline metrics locally (no network or keys required):

```bash
cargo test inference
# or run the server and query GET /api/accuracy
curl -s http://localhost:4020/api/accuracy
```

## Store backup and restore

Back up the file-backed JSON stores (`accounts.json`, `fixing.json`, `snapshot.json`) with `scripts/backup-store.sh` and restore them with `scripts/restore-store.sh`. See [docs/STORE-BACKUP.md](docs/STORE-BACKUP.md) for backup/restore commands, systemd timer units, restore-drill steps, and retention.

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

The Docker image is multi-stage (`rust:1-slim` builder with `Cargo.lock` copied for reproducible builds, `debian:bookworm-slim` runtime), runs as a non-root `rackcite` user, listens on port `4020`, and bundles `data/quotes.json` for fallback pricing. Mount a writable volume at `/app/data` to persist receipts, accounts, and fixing history across container restarts. The `clients/` directory is not needed in the image.

## Architecture

One Rust binary serves UI, JSON API, and the x402 paid endpoint. Modules: `main.rs` (router/handlers/OpenAPI/parameter validation/auth/CSRF/rate limit), `accounts.rs` (Argon2id accounts, hashed sessions and API keys, CSRF, watchlist, usage history, atomic account store), `catalog.rs` (39 GPUs / 50 variants catalog, fuzzy lookup, provider mappings), `ui.rs` (server-rendered premium UI, live market board, embedded owner assets + vendored Three.js hero), `compare.rs` (comparable-only ranking, hashes, live RunPod + live Vast.ai + curated fallback, replay), `live.rs` (cached quote comparisons, live feed, public activity ring), `fixing.rs` (hash-chained fixing snapshots), `gateway.rs` (research-gateway snapshot refresh), `x402.rs` (challenge + facilitator verify/settle), `receipts.rs` (atomic file-backed store), `perks.rs`, `inference.rs`, `analytics.rs`. Full diagram and data flow: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). API reference: [docs/API.md](docs/API.md) and live [`/docs`](https://rackcite.sieralabs.com/docs).

## Limitations

- **Quote freshness and availability:** Live RunPod public GraphQL (cloud-flag gated) and live Vast.ai verified bundles (RAM-filtered cheapest listing) are attempted with a 5s timeout where mapped. Other rows come from research-gateway evidence (`sourceType: gateway-evidence`) when refreshed, otherwise curated snapshots (RunPod/Vast H100 snapshots, Lambda 1x GPU rows, Hyperstack per-GPU pages, and Shadeform marketplace rows; checked 2026-12-24). Per-provider row counts, newest/oldest `checkedAt`, and labelled/excluded counts are derived at request time in `/status` `providers` and rendered on `/`, `/docs#freshness`, and `/accuracy`. Always inspect `sourceType`, `sourceUrl`, `checkedAt`, `sourcePassage`, `snapshotHash`, and `evidenceId` (when present) per quote row.
- **Comparability:** Rows are compared only when `gpu`, `variant`, and `billing` match the request. Non-comparable same-GPU rows are excluded from the ranking, returned under `rejectedQuotes` with `rejectionReasons`, and explained in `notes`. Some catalog variants have only curated rows (Lambda/Hyperstack/Shadeform) or no rows at all (never filled with invented prices). Shadeform rows are marketplace prices for 1x on-demand instance types and are never derived by dividing multi-GPU node prices.
- **Market variance:** Listed prices do not guarantee inventory, regional availability, spot capacity, or identical network/storage terms at deploy time. Live Vast.ai rows are one cheapest verified host listing at check time; refreshed Vast.ai figures from the gateway are Aliteq-reported typical on-demand values; curated Vast.ai values are point-in-time snapshots. Shadeform is a marketplace whose `hourly_price` reflects the underlying cloud's price and availability can change; marketplace rates fluctuate by host.
- **Settlement dependency:** Paid access requires a reachable facilitator and Monad mainnet settlement. Facilitator outages fail closed; RackCite never serves paid data without settlement.
- **File-backed receipts:** Receipts are stored in a local JSON file (`RECEIPTS_FILE`), not a replicated database. Use durable storage in production.
- **Status endpoint scope:** `/status` reflects environment configuration and fallback labels (`public-fallback`, `pending-approval`), plus an additive `providers` freshness object derived at request time from `data/quotes.json`; it is not live RPC health checks or proof of third-party approval.
- **Inference passes not wired into quotes:** LLM extraction and exception passes are non-authoritative and currently standalone (`run_inference` is not called by `/api/quote`); quoted prices always come from `compare_quotes`, never from an LLM.
- **Rate limits are in-memory per instance:** login/signup counters reset on restart and are not shared across replicas; they are a basic abuse guard, not a distributed auth perimeter.
- **Fixing history starts when recording starts:** the hash chain only covers snapshots this server recorded; there is no historical backfill, and alerts are not live.
- **Mainnet receipts are empty:** no mainnet x402 payment has settled yet; `/receipts` shows an honest empty state plus the labelled testnet-only proof. Account receipt lists are empty until a paid quote settles with that session/API key.
- **Perks, inference, and PostHog are not active claims:** status labels reflect environment-variable presence only; model accuracy is unmeasured and PostHog is a no-op without a key. The `/perks` route remains unlinked from public navigation.

> Receipt storage is single-writer by design: run one RackCite process per RECEIPTS_FILE. The curated quote snapshot is embedded in the binary, so mounting a writable receipts directory never removes fallback pricing.

## License

MIT — see [LICENSE](LICENSE).

## Agent surface

- `GET /llms.txt` — agent-readable summary with free and paid entry points.
- `GET /.well-known/x402` — x402 discovery: paid resource, scheme `exact`, networks `eip155:143` (Monad primary) and `eip155:8453` (Base second), 0.02 USDC, contact `hello@sieralabs.com`.
- `POST /mcp` — MCP JSON-RPC (`initialize`, `tools/list`, `tools/call`): `gpu_catalog`, `preview_verdict`, `replay_example`, `quote_challenge`, `rackcite_fixing`, `rackcite_live`. Payment itself happens over HTTP `GET /api/quote` (unpaid → HTTP 402).
- OpenAPI `/api/quote` carries `x-payment-info` so agents read the price before calling.

Price ladder: free preview verdict ($0, limited fields) → full cited ranking (0.02 USDC/query) → fixing history + live feed (free, real data) → alerts (planned, not live).
