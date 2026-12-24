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
  |-- UI pages      /  /console  /dashboard(auth)  /login  /signup
  |                 /fixing  /receipts(HTML)  /docs
  |-- account POSTs /logout  /dashboard/api-keys[/revoke]
  |                 /dashboard/watchlist[/remove]  (session + CSRF)
  |-- partials      /partials/preview  (console fragment swap)
  |-- free API      /health  /api/preview  /api/replay  /api/receipts
  |                 /api/catalog  /api/live/feed  /api/fixing[/history]
  |                 /status  /api/accuracy  /openapi.json
  |-- paid API      /api/quote  (x402 v2 exact, 0.02 USDC, eip155:143 primary / eip155:8453 second)
  |-- admin         POST /admin/refresh-snapshot (token, fail-soft)
  |
  +-- accounts.rs   Argon2id accounts, SHA-256 session/API-key hashes,
  |                 CSRF tokens, rate limiter, watchlist, usage counters,
  |                 quote history, atomic account store (0600)
  +-- catalog.rs    static GPU catalog (39 unique GPUs, 50 variants;
  |                 memoryGb, optional runpod_id / vast_name, fuzzy
  |                 normalize_key lookup, per-GPU default variant)
  +-- compare.rs    comparable-only ranking, rejected rows, snapshot
  |                 SHA-256, live RunPod GraphQL + live Vast.ai bundles
  |                 parsers (pure, fixture-tested) + curated/gateway
  |                 fallback, deterministic replay example
  +-- live.rs       cached comparisons (60s TTL, bounded concurrency),
  |                 live feed aggregation, real-only public activity ring
  +-- fixing.rs     hash-chained fixing snapshots (SHA-256 chain,
  |                 atomic file, dedupe by interval, 500-entry cap)
  +-- gateway.rs    research-gateway snapshot refresh (Lambda H100 SXM /
  |                 Vast.ai typical evidence rows, 6h loop, atomic file)
  +-- x402.rs       payment challenge, facilitator verify/settle
  +-- receipts.rs   file-backed receipt store (atomic writes, attempts
  |                 recorded before settle for reconciliation)
  +-- perks.rs      env-presence provider/RPC status labels
  +-- inference.rs  two independent env-gated extraction passes +
  |                 deterministic-baseline accuracy report
  +-- analytics.rs  env-gated PostHog capture (no key = no-op)
  +-- ui.rs         server-rendered premium-black UI, live board JS,
  |                 escaping, embedded assets, Three.js hero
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
- **Lambda / Hyperstack / Shadeform curated & gateway:** `data/quotes.json`
  (embedded via `include_str!` with working-directory override for local
  editing) holds the H100 RunPod/Vast.ai/Lambda snapshots plus Lambda
  `lambda.com/pricing` 1x GPU curated rows (B200 SXM $7.99, GH200 standard
  $2.59, A100 SXM-40GB $1.99, A100 PCIe-40GB $1.99, A10 standard $1.29,
  RTXA6000 standard $1.09, QuadroRTX6000 standard $0.69, checked
  `2026-12-24T13:50:00Z`, `sourcePassageKind: provider-page`), Hyperstack
  direct-provider 1x on-demand per-GPU rows (9 variants, checked
  `2026-12-24T20:06:59Z`, `provider-page`), and Shadeform marketplace 1x
  on-demand instance-type rows (15 variants from
  `https://api.shadeform.ai/v1/instances/types`, `hourly_price` cents/hr,
  checked `2026-12-24T20:07:07Z`, `live-api-field`). Gateway-refreshed Lambda
  H100 SXM and Vast.ai typical rows overlay on `provider + gpu + variant +
  billing`. Live RunPod and live Vast.ai rows use the same `overlay_rows` key so
  only matching `provider + gpu + variant + billing` rows are replaced; other
  tiers or variants are left untouched. Entries without `runpod_id` and
  `vast_name` (`GH200 standard`, `A10 standard`, `A100 PCIe-40GB`) are
  curated-only (Lambda, plus Shadeform where listed). Per-provider freshness is
  derived at request time from `data/quotes.json` metadata and catalog live
  mappings (`compare::provider_freshness_json`), exposed in `/status` under
  `providers` and rendered on `/`, `/docs`, and `/accuracy`.
  Missing prices are never invented; an unsourced variant yields an empty
  ranked set (`cheapestProvider: null`).
- **Replay:** fixed H100 SXM example rows in code, checked 2026-12-24, used by
  the landing verdict/table and `GET /api/replay`. Labelled example, not live;
  deterministic numbers/verdict and hash format are unchanged.

## Accounts, sessions, and API keys

- `accounts.rs` owns the JSON account store (`ACCOUNT_STORE_FILE`, default
  `data/accounts.json`), written atomically via temp file + rename with
  best-effort `0600` permissions. An existing unreadable/malformed file fails
  startup (preserved, never overwritten with empty state); mutations roll back
  in memory when persistence fails. It holds users (Argon2id password hashes),
  sessions (SHA-256 token hashes, CSRF token, 7-day expiry), API keys
  (SHA-256 hashes, display prefix/name, last-used, revoked timestamp), usage
  counters, per-user quote history, watchlist, and receipt-owner links.
- Session cookie `rackcite_session` is `HttpOnly`, `SameSite=Lax`, `Path=/`,
  7-day `Max-Age`, and `Secure` only when `X-Forwarded-Proto: https`.
  Logout deletes the server-side session. Expired sessions are rejected and
  pruned during lookups.
- Every POST form requires `_csrf`: session-bound token when authenticated,
  double-submit `rackcite_csrf` cookie + hidden field when anonymous, compared
  in constant time. Login failures are rate limited in-memory per email+IP
  (10 / 15 min); signup attempts per IP (20 / hour). `X-Forwarded-For` is
  trusted only when the socket peer is a private/loopback proxy (e.g. Traefik),
  otherwise the socket peer IP is used. Counters reset on restart and are not
  shared across replicas.
- `X-API-Key` / `Authorization: Bearer rc_live_...` on `/api/preview` and
  `/api/quote` identifies the account for usage, history, and receipt links;
  invalid/revoked presented keys return `401`. Keys never bypass x402.
- Unpaid `/api/quote` records a `quote-challenge` usage row and public activity
  event; settled payments record `quote-paid` and link the receipt to the
  session/API-key owner. No PII is stored in the public activity ring.

## Live feed and fixing chain

- `live.rs` wraps `compare_quotes` with a bounded 60-second cache (expired
  entries evicted, oldest evicted at capacity) and a concurrency semaphore so
  the landing page, console, dashboard, `/api/live/feed`, MCP, and the fixing
  loop share results without hammering RunPod/Vast.ai. Fixing store read
  failures surface as `fixingAvailable: false` / `fixingError` and an error
  state on `/fixing`, distinct from an empty history. The public
  activity ring keeps the latest 200 events (kind/gpu/variant/time only) and is
  merged with persisted settled receipts and recorded fixings when serving the
  feed; empty means genuinely no events.
- `fixing.rs` records a snapshot on startup and every `FIXING_INTERVAL_SECS`
  (default 3600, min clamp 60) for every catalog variant that has a real
  comparable quote (all 50 attempted; absent variants are never invented or
  carried forward); an empty startup snapshot is skipped without preventing
  history from starting later. Entries are hash-chained (`sha256(prevHash +
  canonicalRows + recordedAt)`), capped at 500 (sliding window; retained entries
  still verify internally), persisted atomically to `FIXING_FILE`, and verified
  on every read. Full-catalog scope began with the first snapshot after the
  full-catalog release; legacy entries cover the 6 top variants and still verify
  byte-identically. The live ticker keeps the 6 top variants so the homepage
  does not bloat. History starts at the first recorded snapshot.
- The browser polls `/api/live/feed` every 15 seconds while visible and on
  screen (IntersectionObserver), instead of SSE, so proxies such as Traefik
  never hold idle streams. Ticker motion pauses on hover/focus, offscreen or
  hidden tabs, and under `prefers-reduced-motion`; the Three.js hero listens
  for `rackcite:feed-tick` and pulses briefly unless reduced motion is set.

## State and deployment

- Receipts: `RECEIPTS_FILE` JSON array, single-writer by design.
- Accounts: `ACCOUNT_STORE_FILE` JSON, atomic writes, `0600` best-effort.
- Fixings: `FIXING_FILE` JSON array, atomic writes, 500-entry sliding window.
- Snapshot: `SNAPSHOT_FILE` JSON (`updatedAt`, `rows`, `attempts`).
- Docker image: multi-stage Rust build with `Cargo.lock` copied for
  reproducible dependency resolution, non-root runtime, port `4020`, no
  `clients/` needed in the image. Mount a writable volume at `/app/data` to
  persist receipts, accounts, and fixings.
- Configuration is environment-only; see the README table. Secrets are
  never logged or returned by `/status`.
