# RackCite architecture

One Rust binary (axum + tokio) serves the web UI, the JSON API, and the
x402 paid endpoint. No database, no frontend build step: HTML is
server-rendered from `src/ui.rs` with embedded CSS/JS, a lazy Three.js
GPU-rack hero (vendored, self-hosted, reduced-motion safe), and owner
brand assets are embedded with `include_bytes!` and served from the binary.

```text
agent / browser
      |
      v
axum router (src/main.rs)  -- security headers on every response
  |-- UI pages      /  /dashboard  /receipts(HTML)  /perks  /docs
  |-- partials      /partials/preview  (dashboard fragment swap)
  |-- free API      /health  /api/preview  /api/replay  /api/receipts
  |                 /api/catalog  /status  /api/accuracy  /openapi.json
  |-- paid API      /api/quote  (x402 v2 exact, 0.02 USDC, eip155:143)
  |-- admin         POST /admin/refresh-snapshot (token, fail-soft)
  |
  +-- catalog.rs    static GPU catalog (39 unique GPUs, 50 variants;
  |                 memoryGb, optional runpod_id / vast_name, fuzzy
  |                 normalize_key lookup, per-GPU default variant)
  +-- compare.rs    comparable-only ranking, rejected rows, snapshot
  |                 SHA-256, live RunPod GraphQL + live Vast.ai bundles
  |                 parsers (pure, fixture-tested) + curated/gateway
  |                 fallback, deterministic replay example
  +-- gateway.rs    research-gateway snapshot refresh (Lambda H100 SXM /
  |                 Vast.ai typical evidence rows, 6h loop, atomic file)
  +-- x402.rs       payment challenge, facilitator verify/settle
  +-- receipts.rs   file-backed receipt store (atomic writes, attempts
  |                 recorded before settle for reconciliation)
  +-- perks.rs      env-presence perk/RPC status labels
  +-- inference.rs  two independent env-gated extraction passes +
  |                 deterministic-baseline accuracy report
  +-- analytics.rs  env-gated PostHog capture (no key = no-op)
  +-- ui.rs         server-rendered premium-black UI, escaping, assets
```

## Data flow for a paid quote

1. Parameters are validated first (`gpu`, `hours`, `variant`, `billing`)
   against `catalog.rs`: `gpu` normalizes via `normalize_key` (uppercase,
   spaces/`-`/`_` stripped) to a canonical catalog GPU (default `H100`);
   `variant` must match a variant of that GPU via `lookup_variant` (default
   `default_variant(gpu)` = first catalog entry, so H100 → SXM and A100 →
   PCIe-80GB). Invalid `gpu` or GPU/variant mismatch returns `400` before any
   payment step. `spot`/`reserved` billing are rejected with `400` until
   comparable rows exist.
2. Unpaid requests get the `402` x402 challenge (header + body).
3. With `PAYMENT-SIGNATURE`, the facilitator verifies; the comparison is
   computed before settling so a comparison failure detected before
   settlement does not charge. (A connection failure after successful
   settlement can still leave delivery uncertain — reconcile via
   `/receipts` before paying again.)
4. A `settlement_attempted` receipt is persisted, then settlement runs.
   Unknown/pending outcomes are recorded for reconciliation; the server
   fails closed with `402` and no quote data.
5. On settle success, a `settled` receipt is stored and the comparison
   plus receipt is returned with `PAYMENT-RESPONSE`.

## GPU catalog (`src/catalog.rs`)

`CATALOG: &[GpuVariant]` holds 50 entries across 39 GPUs, each with
`memory_gb`, `runpod_id: Option<&'static str>`, and
`vast_name: Option<&'static str>`. `normalize_key` powers `lookup_gpu`,
`variants_for`, `lookup_variant`, and `default_variant`; `gpu_list` and
`catalog_count` drive UI copy, dashboard selects, OpenAPI enums, and
`GET /api/catalog`. The catalog never contains prices — only model/variant
identity, memory, and provider mapping IDs.

## Pricing sources

- **RunPod Secure/Community (live):** for any catalog entry with `runpod_id`,
  `compare_quotes` posts `gpuTypes { id secureCloud communityCloud
  securePrice communityPrice }` to `https://api.runpod.io/graphql` with a
  5-second timeout. `parse_runpod_live` is a pure parser that emits
  `RunPod Secure` only when `secureCloud == true && securePrice > 0` and
  `RunPod Community` only when `communityCloud == true && communityPrice > 0`
  (never emitting placeholder prices of unavailable cloud tiers). Passages are
  `gpuTypes[id="..."]` field references with `sourcePassageKind: live-api-field`.
- **Vast.ai (live):** for any catalog entry with `vast_name`,
  `GET https://console.vast.ai/api/v0/bundles/?q=<percent-encoded JSON>` (no
  API key, 5-second timeout, tiny local percent-encoder) requests
  `verified=true`, `rentable=true`, `num_gpus=1`, `gpu_name` equal to
  `vast_name`, ordered by `dph_total` ascending. Pure parser `parse_vast_live`
  filters offers to `gpu_ram` (MB) within 92%..108% of `memory_gb * 1024`
  (rejecting modded 48GB RTX 4090s and wrong-memory A100 SXM4 offers) and picks
  the cheapest passing offer with full `f64` `dph_total` and exact 4dp passage
  (`offers[id=...].dph_total = ...`, `sourceType: live-api`). This is a specific
  cheapest verified marketplace listing (host varies), not a typical rate.
- **Lambda / Vast.ai curated & gateway:** `data/quotes.json` (embedded via
  `include_str!` with working-directory override for local editing) holds the
  H100 RunPod/Vast.ai/Lambda snapshots plus Lambda `lambda.com/pricing` 1x GPU
  curated rows (B200 SXM $7.99, GH200 standard $2.59, A100 SXM-40GB $1.99,
  A100 PCIe-40GB $1.99, A10 standard $1.29, RTXA6000 standard $1.09,
  QuadroRTX6000 standard $0.69, checked `2026-12-24T13:50:00Z`,
  `sourcePassageKind: provider-page`). Gateway-refreshed Lambda H100 SXM and
  Vast.ai typical rows overlay on `provider + gpu + variant + billing`.
  Live RunPod and live Vast.ai rows use the same `overlay_rows` key so only
  matching `provider + gpu + variant + billing` rows are replaced; other tiers
  or variants are left untouched. Entries without `runpod_id` and `vast_name`
  (`GH200 standard`, `A10 standard`, `A100 PCIe-40GB`) are curated-only.
  Missing prices are never invented; an unsourced variant yields an empty
  ranked set (`cheapestProvider: null`).
- **Replay:** fixed H100 SXM example rows in code, checked 2026-12-24, used by
  the landing verdict/table and `GET /api/replay`. Labelled example, not live;
  deterministic numbers/verdict and hash format are unchanged.

## State and deployment

- Receipts: `RECEIPTS_FILE` JSON array, single-writer by design.
- Snapshot: `SNAPSHOT_FILE` JSON (`updatedAt`, `rows`, `attempts`).
- Docker image: multi-stage Rust build, non-root runtime, port `4020`.
  Mount a writable volume at `/app/data` to persist receipts/snapshot.
- Configuration is environment-only; see the README table. Secrets are
  never logged or returned by `/status`.
