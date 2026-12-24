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
  |                 /status  /api/accuracy  /openapi.json
  |-- paid API      /api/quote  (x402 v2 exact, 0.02 USDC, eip155:143)
  |-- admin         POST /admin/refresh-snapshot (token, fail-soft)
  |
  +-- compare.rs    comparable-only ranking, rejected rows, snapshot
  |                 SHA-256, live RunPod GraphQL + curated fallback,
  |                 deterministic replay example
  +-- gateway.rs    research-gateway snapshot refresh (Lambda/Vast.ai
  |                 evidence rows, 6h loop, atomic snapshot file)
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

1. Parameters are validated first (`gpu`, `hours`, `variant`, `billing`);
   `spot`/`reserved` are rejected with `400` until comparable rows exist.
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

## Pricing sources

- **RunPod** Secure/Community: live public GraphQL per paid request,
  curated fallback (`data/quotes.json`, embedded in the binary).
- **Lambda / Vast.ai**: research-gateway evidence refresh into
  `SNAPSHOT_FILE` (default `data/snapshot.json`), overlaying curated rows
  by provider+variant+billing. Fail-soft: errors keep prior rows.
- **Replay**: fixed example rows in code, checked 2026-12-24, used by the
  landing verdict/table and `GET /api/replay`. Labelled example, not live.

## State and deployment

- Receipts: `RECEIPTS_FILE` JSON array, single-writer by design.
- Snapshot: `SNAPSHOT_FILE` JSON (`updatedAt`, `rows`, `attempts`).
- Docker image: multi-stage Rust build, non-root runtime, port `4020`.
  Mount a writable volume at `/app/data` to persist receipts/snapshot.
- Configuration is environment-only; see the README table. Secrets are
  never logged or returned by `/status`.
