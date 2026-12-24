# RackCite API

Base URL (live): `https://rackcite.sieralabs.com`

Contact: `hello@sieralabs.com` — https://rackcite.sieralabs.com

Machine-readable spec: [`GET /openapi.json`](https://rackcite.sieralabs.com/openapi.json).
Human docs page: [`GET /docs`](https://rackcite.sieralabs.com/docs).

Before an agent rents a GPU, RackCite tells it which comparable quote is
cheapest right now — same GPU, same variant, same billing mode, every row sourced
and timestamped — for 0.02 USDC via x402 on Monad mainnet (eip155:143, primary rail) or Base mainnet (eip155:8453, second rail). The catalog covers **39 GPU
models and 50 variants** (H100, H200, B200, A100, RTX 4090, and more). "Right now"
means the latest available sourced rows (live RunPod GraphQL and live Vast.ai
verified listings where mapped, gateway evidence, or curated Lambda snapshots);
check each row's `checkedAt` before renting.

## Endpoints

| Method | Path | Payment | Description |
| --- | --- | --- | --- |
| `GET` | `/` | Free | Landing page with example verdict, live market board, and cited price table |
| `GET` | `/console` | Free | **Public preview console (no login needed)**: real cheapest limited verdict, locked items list, paid-quote panel, live market board |
| `GET` | `/dashboard` | Session | **Authenticated account dashboard**; unauthenticated → `303 /login?next=/dashboard` |
| `GET`, `POST` | `/signup` | Free (CSRF) | Create account (email + password ≥10 chars, Argon2id); sets session cookie |
| `GET`, `POST` | `/login` | Free (CSRF) | Log in; generic errors; 10 failed attempts per email+IP / 15 min → `429` |
| `POST` | `/logout` | Session + CSRF | Delete server-side session and clear cookie (GET is a safe redirect) |
| `POST` | `/dashboard/api-keys` | Session + CSRF | Create named API key; full `rc_live_...` shown once |
| `POST` | `/dashboard/api-keys/revoke` | Session + CSRF + `confirm=yes` | Revoke own API key |
| `POST` | `/dashboard/watchlist` | Session + CSRF | Add GPU + variant (catalog-validated) + target USD/hour > 0 |
| `POST` | `/dashboard/watchlist/remove` | Session + CSRF | Remove own watchlist item |
| `GET` | `/partials/preview` | Free | HTML fragment of the real limited verdict (cheapest row only), locked list, and paid panel |
| `GET` | `/fixing` | Free | Hash-chained fixing history page (dated rows, truncated hashes, H100 SXM sparkline) |
| `GET` | `/api/fixing` | Free | Latest fixing snapshot + `chainValid` + metadata |
| `GET` | `/api/fixing/history?limit=` | Free | Dated fixing entries (1..=500, default 50) |
| `GET` | `/api/live/feed` | Free | Live market board feed (15s polling) |
| `GET` | `/receipts` | Free | Receipts page for browsers; JSON for API clients (see negotiation below) |
| `GET` | `/api/receipts` | Free | Always JSON: `{"receipts":[...]}` |
| `GET` | `/docs` | Free | Human-readable API documentation |
| `GET` | `/health` | Free | `{"ok":true,"service":"rackcite"}` |
| `GET` | `/api/preview` | Free | Limited preview (`limited: true`): real cheapest comparable verdict and cheapest row only; full ranking, other prices, and source details locked |
| `GET` | `/api/replay` | Free | Deterministic H100 SXM example with exact passages, hashes, rejected rows |
| `GET` | `/api/catalog` | Free | GPU/variant catalog with memoryGb, `liveProviders`, `curatedProviders` (`{gpus, count, variantCount, notes}`) |
| `GET` | `/api/quote` | x402 0.02 USDC | Current sourced comparable comparison + settlement receipt |
| `GET` | `/status` | Free | Provider, RPC, inference, analytics, research-gateway, and additive per-provider freshness status (`providers` derived at request time from `data/quotes.json`; env presence only for config keys) |
| `GET` | `/api/accuracy` | Free | Deterministic-baseline accuracy report; model accuracy not measured yet |
| `GET` | `/openapi.json` | Free | OpenAPI 3.1 document |
| `POST` | `/admin/refresh-snapshot` | Admin token | Refresh Lambda/Vast.ai snapshot rows via the research gateway (fail-soft) |

## Quote parameters

Used by `/api/preview`, `/api/quote`, `/console`, and `/partials/preview`:

| Parameter | Values | Default | Notes |
| --- | --- | --- | --- |
| `gpu` | Any of the 39 catalog GPUs (e.g. `H100`, `H200`, `B200`, `A100`, `RTX4090`, `MI300X`, `L40S`, `GH200`; full list via `GET /api/catalog`) | `H100` | Case-insensitive and normalized by stripping spaces/`-`/`_` (`rtx 4090`, `RTX-4090` → `RTX4090`); canonical GPU returned. Invalid → `400` listing all allowed GPUs |
| `hours` | integer `1..=8760` | `168` | Totals are `pricePerHourUsd × hours` |
| `variant` | Variants belonging to the selected `gpu` (`variants_for(gpu)`) | First catalog entry for `gpu` (`H100` → `SXM`, `A100` → `PCIe-80GB`, `RTX4090` → `standard`) | Only matching variants are ranked. Must match a variant of that GPU (`sxm-80gb` → `SXM-80GB`); mismatch (e.g. `gpu=RTX4090&variant=SXM`) → `400` listing allowed variants for that GPU |
| `billing` | `on-demand` | `on-demand` | `spot`/`reserved` return `400` until comparable rows are sourced, so payment never settles for an empty comparison |

Duplicate parameters are rejected. Invalid values return
`400 {"error":"invalid_parameters","message":"..."}` before any payment step.

## Freshness SLA

Every preview verdict/row and paid quote row carries a `freshness` object:

```json
{
  "status": "fresh",
  "ageSeconds": 42,
  "thresholdSeconds": 3600,
  "sourceType": "live-api",
  "checkedAt": "2026-12-24T18:00:00Z",
  "checkedDate": "2026-12-24"
}
```

- `sourceType`: `live-api` for stored `live-api` and `gateway-evidence` rows;
  `curated` otherwise.
- Live-api rows with `ageSeconds <= 3600` are `fresh`. Older live-api rows are
  `stale` and excluded from ranking and verdict (they appear only in
  `rejectedQuotes` with a stale reason).
- Curated rows have `status: "curated"` and `thresholdSeconds: 604800` (7 days).
  Rows older than 7 days stay included but are labelled curated with their
  `checkedDate` shown in the preview badge. Curated rows older than 30 days
  (`maxAgeSeconds: 2592000`) are excluded entirely.
- Paid `GET /api/quote` refuses explicitly with HTTP `503`
  `{"error":"no_fresh_live_rows","code":"no_fresh_live_rows","charged":false,"settlementAttempted":false,...}`
  when no fresh live-api row exists. The facilitator signature verify step runs
  before this check, but settlement is never called, so no payment is charged.
  The free preview still returns labelled curated data when available.

## GPU catalog (`GET /api/catalog`)

Free JSON describing `src/catalog.rs` (verified 2026-12-24 against RunPod GraphQL
`gpuTypes` and the Vast.ai bundles API):

```json
{
  "gpus": [
    {
      "gpu": "H100",
      "variants": [
        { "variant": "SXM", "memoryGb": 80, "liveProviders": ["RunPod (Secure/Community where offered)", "Vast.ai (cheapest verified listing)"], "curatedProviders": ["RunPod", "Vast.ai", "Lambda"] },
        { "variant": "NVL", "memoryGb": 94, "liveProviders": ["RunPod (Secure/Community where offered)"], "curatedProviders": [] }
      ]
    }
  ],
  "count": 39,
  "variantCount": 50,
  "notes": "..."
}
```

`liveProviders` lists live API mappings only (`RunPod Secure`/`RunPod Community`
where `runpod_id` exists, `Vast.ai` where `vast_name` exists); `curatedProviders`
lists providers with a sourced snapshot row in `data/quotes.json`. Lambda is
**curated-snapshot only** where curated rows exist in `data/quotes.json`:
H100 SXM $4.89 / PCIe $3.79, and 1x GPU rows checked `2026-12-24T13:50:00Z` from
`https://lambda.com/pricing` (`sourceType: "curated"`,
`sourcePassageKind: "provider-page"`, `sourceUrl: "https://lambda.com/pricing"`):

| GPU | Variant | $/h | Passage |
| --- | --- | ---: | --- |
| B200 | SXM | 7.99 | `NVIDIA B200 SXM6 180 GB ... PRICE/GPU/HR $7.99 (1x GPU instance)` |
| GH200 | standard | 2.59 | `NVIDIA GH200 96 GB ... PRICE/GPU/HR $2.59 (1x GPU instance)` |
| A100 | SXM-40GB | 1.99 | `NVIDIA A100 SXM 40 GB ... PRICE/GPU/HR $1.99 (1x GPU instance)` |
| A100 | PCIe-40GB | 1.99 | `NVIDIA A100 PCIe 40 GB ... PRICE/GPU/HR $1.99 (1x GPU instance)` |
| A10 | standard | 1.29 | `NVIDIA A10 24 GB ... PRICE/GPU/HR $1.29 (1x GPU instance)` |
| RTXA6000 | standard | 1.09 | `NVIDIA A6000 48 GB ... PRICE/GPU/HR $1.09 (1x GPU instance)` |
| QuadroRTX6000 | standard | 0.69 | `NVIDIA Quadro RTX 6000 24 GB ... PRICE/GPU/HR $0.69 (1x GPU instance)` |

Catalog variants with no `runpod_id` and no `vast_name` (`GH200 standard`,
`A10 standard`, `A100 PCIe-40GB`) are curated-only (Lambda rows above, plus
Shadeform for `GH200 standard` and `A10 standard`).
Variants/models with no sourced curated or live row return an empty `quotes`
array with `cheapestProvider: null` — RackCite never invents a price.

### Additional curated providers (added 2026-12-24)

- **Hyperstack** (`sourceType: "curated"`, `sourcePassageKind: "provider-page"`,
  `checkedAt: "2026-12-24T20:06:59Z"`): 9 direct-provider 1x on-demand per-GPU
  rows from `https://www.hyperstack.cloud/gpu-pricing` and per-GPU pages, each
  with its own `sourceUrl` and a verbatim provider-page passage. H100 SXM $3.84,
  H100 PCIe $2.70, H200 SXM $5.00, A100 SXM-80GB $1.75, A100 PCIe-80GB $1.40,
  L40 $1.00, RTXA4000 $0.15, RTXA6000 $0.50, RTXPRO6000 Server-96GB $2.10.
  No request-time live fetch.
- **Shadeform** (`sourceType: "curated"`, `sourcePassageKind: "live-api-field"`,
  `checkedAt: "2026-12-24T20:07:07Z"`): 15 cheapest available `on_demand` 1x GPU
  instance-type rows from the public API
  `https://api.shadeform.ai/v1/instances/types` (`hourly_price` in cents/hr;
  passage records cloud, instance type, `configuration.num_gpus = 1`, GPU type,
  VRAM, interconnect, and availability). GH200 standard $2.29, A10 standard
  $1.29, A100 SXM-40GB $1.36, A100 SXM-80GB $1.43, A100 PCIe-80GB $1.40, A40
  $1.86, H100 PCIe $3.13, H200 SXM $7.26, L4 $0.95, L40 $0.89, L40S $0.98,
  RTX4090 $0.60, RTX6000Ada $0.74, RTXA4000 $0.15, RTXA6000 $0.53. Shadeform is
  a marketplace, so the price reflects the underlying cloud's price; rows are
  exact variant mappings and multi-GPU node prices are never divided. No
  request-time live fetch.
- **Provider freshness:** `GET /status` adds `providers`: `{generatedAt,
  providerCount, providers:[{provider, sourceType, liveFetch, rowCount,
  curatedRowCount, variantCount, newestCheckedAt, oldestCheckedAt,
  labelledCuratedCount, excludedCount, staleLiveRowCount, freshLiveRowCount,
  freshnessState}], freshnessSla, notes}`. `sourceType` is `live-api` when a
  request-time live fetch exists (RunPod Secure/Community, Vast.ai) and
  `curated` otherwise (Lambda, Hyperstack, Shadeform); all counts and dates are
  derived from `data/quotes.json` at request time. The same table is rendered
  on `/`, `/docs#freshness`, and `/accuracy`.
- **Rejected candidates (checked 2026-12-24):** CoreWeave and Crusoe (no
  unambiguous reachable 1x on-demand per-GPU price table); Nebius (no exact
  variant/price table reachable); FluidStack (HTTP 429 rate-limited);
  TensorDock (redirects to Lightning AI, no reachable pricing table).

## x402 flow (`exact`, two rails: Monad primary, Base second)

Unpaid `GET /api/quote` returns HTTP `402` with exactly two `accepts` entries:
Monad mainnet `eip155:143` first (primary rail) and Base mainnet
`eip155:8453` second, both scheme `exact`, amount `20000` atomic units
(0.02 USDC), same EVM `payTo`, `maxTimeoutSeconds: 300`.

- Monad: USDC asset `0x754704Bc059F8C67012fEd69BC8A327a5aafb603` (6 decimals),
  EIP-712 domain `name: "USDC"`, `version: "2"`.
- Base: USDC asset `0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913` (6 decimals,
  verified on-chain name "USD Coin", version "2", symbol "USDC"), EIP-712
  domain `name: "USD Coin"`, `version: "2"`.

The server routes by the payment payload's network (`paymentPayload.network`
or `paymentPayload.accepted.network`), requires `x402Version: 2` with a
well-typed `accepted` object and authorization (including the Base EIP-712
`name: "USD Coin"`, `version: "2"` when supplied), rejects unsupported networks
(`400 unsupported_network`) and requirement mismatches (`400
payment_requirements_mismatch`) before any facilitator call, and uses the
per-network facilitator (`FACILITATOR_URL` for Monad, `FACILITATOR_URL_BASE`
for Base). Verify/settle failures, timeouts, and non-success responses fail
closed with `402` (with `Cache-Control: no-store`) and never return quote data.
Receipts record `network`, `asset`, `txHash`, and a network-scoped
`idempotencyKey`. The key is reserved atomically before `/settle`: a settled or
in-flight duplicate on the same network returns `409 payment_replay_detected`
with no second settlement; a clean definitive settle failure releases the
reservation; a `settlement_pending` response, timeout, or 5xx keeps a
`settlement_pending:<id>`/`settlement_unknown:<id>` record, and retrying the
identical payload re-submits the identical body directly to `/settle` (without
a second `/verify`) to reconcile. Legacy `X-PAYMENT` is accepted as a fallback
request header. No settled Base payment is claimed until one is recorded on
`/receipts`.

1. Unpaid `GET /api/quote?...` returns HTTP `402` with a base64
   `PAYMENT-REQUIRED` header and the same x402 v2 JSON in the body.
2. Sign the requirements with an x402 client and retry with
   `PAYMENT-SIGNATURE: base64(JSON.stringify(paymentPayload))` (legacy
   `X-PAYMENT` is also accepted).
3. The server verifies, then reserves the network-scoped replay key, then
   settles through the configured facilitator. It fails closed: any
   verify/settle failure returns another `402` and no quote data. A pending or
   unknown outcome is recorded and can be reconciled by retrying the identical
   payload (re-submitted to `/settle`) or checking `/receipts` — do not create
   a new payment before checking. Facilitator calls use
   `FACILITATOR_TIMEOUT_SECS` (default 120s).
4. On success the body is the comparison JSON plus a `receipt` object, and
   `PAYMENT-RESPONSE` carries the base64 settle result with the selected
   `network`.

```bash
BASE=https://rackcite.sieralabs.com

# Free limited preview: real cheapest verdict; other provider prices and sources locked
curl -s "$BASE/api/preview?gpu=H100&hours=168&variant=SXM&billing=on-demand"
curl -s "$BASE/api/catalog"
curl -s "$BASE/api/preview?gpu=RTX4090"   # variant defaults to standard
curl -s "$BASE/api/replay"
curl -i -s "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"   # 402 challenge
curl -s "$BASE/api/receipts"
curl -s "$BASE/status"
curl -s "$BASE/api/accuracy"
```

## Free limited preview (`GET /api/preview`)

`/api/preview` runs the same comparison engine as paid `GET /api/quote`
and returns a limited projection for the exact requested `gpu`, `variant`,
`hours`, and `billing`:

- Top-level flags and metadata: `limited: true`, `redacted: false`, `gpu`,
  `variant`, `hours`, `billing`, `generatedAt`.
- `verdict`: `cheapestProvider`, `pricePerHourUsd`, `totalUsd`,
  `savingsVsMostExpensiveUsd`, `quoteCount` (comparable quotes checked),
  `rejectedCount` (rejected as non-comparable), `checkedAt`, and `sourceType`
  from the real cheapest comparable row. `cheapestProvider` and
  `savingsVsMostExpensiveUsd` are also mirrored at the top level.
- `quotes`: an array of **at most one** row — only the real cheapest comparable
  row — with only the keys `provider`, `pricePerHourUsd`, `totalUsd`,
  `checkedAt`, `sourceType`, and `comparable`. Keys such as `sourceUrl`,
  `sourcePassage`, `sourcePassageKind`, `snapshotHash`,
  `snapshotHashAlgorithm`, `evidenceId`, `requestId`, and repeated
  `gpu`/`variant`/`billing` are omitted from preview rows.
- `locked`: `["full ranking", "other provider prices", "sourceUrl",
  "sourcePassage", "snapshotHash", "rejectedQuotes detail"]`.
- `notes`: honest preview notes (the full comparison's `notes` are never
  passed through, since they can mention other providers or prices).
- Zero-quote case: when no comparable quote exists right now, `quotes` is
  `[]`, `quoteCount` is `0`, the verdict price/provider/`checkedAt`/`sourceType`
  fields and `savingsVsMostExpensiveUsd` are `null`, and `notes` state honestly
  that no comparable quote was found and nothing was invented.

Paid `GET /api/quote` unlocks the full ranking, other provider prices, exact
source URLs and passages, and verifiable snapshot hashes for **0.02 USDC**
(`20000` atomic units) on `eip155:143` via x402 v2. Free `GET /api/replay` is
a fixed example with exact passages and hashes. `/console` and
`/partials/preview` render this same limited verdict in HTML.

## Accounts, sessions, CSRF, and API keys

- **Signup/login:** `POST /signup` and `POST /login` accept `application/x-www-form-urlencoded` with `email`, `password`, `_csrf`, and optional `next` (local absolute path only). Email is trimmed/lowercased and shape-validated; password must be at least 10 characters. Passwords are stored only as Argon2id hashes. Wrong password and unknown email return the same generic `401` message; unknown emails still run a dummy Argon2 verify.
- **Session cookie:** `rackcite_session` — `HttpOnly`, `SameSite=Lax`, `Path=/`, `Max-Age=604800` (7 days), `Secure` when `X-Forwarded-Proto: https`. Only the SHA-256 hash of the 32-byte random token is stored server-side; expired sessions are rejected and pruned. `POST /logout` requires CSRF and deletes the session; if deletion cannot be persisted it returns `500` without clearing the cookie rather than claiming success. Login rotation creates the replacement session first, deletes the old session only after creation succeeds, and fails closed if old-session deletion fails. `GET /logout` only redirects to `/`.
- **CSRF:** all POST forms require `_csrf`. Authenticated forms use the session-bound token; anonymous login/signup forms use a double-submit `rackcite_csrf` cookie plus hidden field, compared in constant time. Missing/bad token → `403`.
- **Rate limiting:** in-memory per instance — login: 10 failed attempts per email+IP per 15 minutes → `429` + `Retry-After: 60`; signup: 20 attempts per IP per hour → `429`. The first `X-Forwarded-For` hop is trusted only when the socket peer is a private/loopback proxy (e.g. Traefik on the same host or Docker network); direct public peers use their socket IP, so clients cannot choose a fresh limiter key. Counters reset on restart and are not shared across replicas.
- **API key authentication (optional):** send `X-API-Key: rc_live_...` or `Authorization: Bearer rc_live_...` on `GET /api/preview` and `GET /api/quote`. Valid keys attribute usage counters, quote history, and settled receipts to the account; a presented invalid/revoked key returns `401 {"error":"invalid_api_key","message":"Invalid or revoked API key"}`. API keys never bypass x402 payment. Public preview without any key or session still works.
- **Account dashboard data:** usage counters (`preview`, `quote-challenge`, `quote-paid`), API key list (prefix/name/created/lastUsed/revoked), watchlist with real cheapest verdict + delta vs target (or honest "no comparable quote right now"), quote history, and account-linked receipts (empty until a paid quote settles with that session/key). Watchlist variants must belong to the selected GPU (defaults derived from the catalog, H100 → SXM) and target prices must be at least 0.01 USD/hour. An unreadable account store fails startup (preserving the file) instead of starting empty.

## Live market board (`GET /api/live/feed`)

`{generatedAt, pollIntervalSecs, ticker[], counters{catalogModels, catalogVariants, comparableQuotes, providers, rejected}, activity[], fixing, fixingAvailable, fixingError, fixingSparkline, notes}`

- `ticker[]`: one row per top variant with a real comparable quote (H100 SXM, H200 SXM, B200 SXM, A100 PCIe-80GB, RTX4090 standard, RTX5090 standard): `gpu`, `variant`, `provider`, `pricePerHourUsd`, `total168h`, `checkedAt`, `deltaVsPrevFixingPct` (nullable; null when no prior fixing row exists).
- `activity[]`: real recent events only (`preview`, `quote-challenge`, `receipt`, `fixing`) with kind, gpu/variant when relevant, and timestamp — no email, IP, user id, or API key prefix. Empty array when no events exist.
- Comparison results are cached up to 60 seconds in a bounded cache that evicts expired entries and oldest entries when full; clients poll every 15 seconds while the tab is visible and the board is on screen. Polling is used instead of SSE so proxies such as Traefik never hold idle streaming connections.
- `fixingAvailable` / `fixingError`: `fixingAvailable: false` plus `fixingError` reports a fixing store read failure distinctly from an empty history (`fixingAvailable: true`, `fixing: null`). The `/fixing` page and MCP `rackcite_fixing` tool also return an unavailable error state instead of empty history.
- `fixingSparkline` carries recorded H100 SXM fixing points and `historyBeginsAt` (null until the first fixing). No historical points are fabricated.

## Fixing history (`GET /api/fixing`, `GET /api/fixing/history`)

Snapshots are recorded on startup and every `FIXING_INTERVAL_SECS` (default 3600, min clamp 60) from real comparable quotes for every catalog variant (all 50 attempted; variants with no comparable quote at fixing time are absent from that entry and never invented or carried forward), persisted atomically to `FIXING_FILE` (max 500 entries, sliding window). Full-catalog fixings began with the first snapshot recorded after the full-catalog release; earlier entries cover the 6 top variants only, and the exact first full-catalog entry time is derived from stored entries as `scope.firstFullScopeEntryAt`. Duplicate snapshots within the interval are skipped; empty snapshots are never written. Each entry: `{id, recordedAt, rows[], prevHash, hash}` with `hash = sha256(prevHash + canonicalRows + recordedAt)` (`canonicalRows`: sorted rows joined as `gpu|variant|provider|priceCents|totalCents|checkedAt` with `;`; genesis `prevHash` is 64 zeros). API responses add derived `variantCount`, `catalogVariantCount`, `absentVariantCount`, `fullScope` per entry and a `scope` summary (`catalogVariantCount`, `earlierScopeVariantCount`, `firstFullScopeEntryAt`, `entriesBeforeFullScope`, `latestVariantCount`, `latestAbsentVariantCount`, `latestCoveragePct`) without changing stored fields or hashes; legacy 6-variant entries verify identically. Entries beyond the 500-entry cap are dropped oldest-first; retained entries still verify internally. `GET /api/fixing` returns `{latest, chainValid, count, historyBeginsAt, intervalSecs, hashAlgorithm, scope, note}`. `GET /api/fixing/history?limit=50` returns `{fixings, count, totalEntries, chainValid, historyBeginsAt, scope}`. History begins at the first recorded snapshot; nothing is backfilled.

## SDK clients and MCP

- `clients/typescript` (`npm install rackcite`): typed dependency-free client (`catalog`, `preview`, `replay`, `fixing`, `fixingHistory`, `liveFeed`, `quoteChallenge`, `mcp`). `quoteChallenge()` returns the parsed HTTP 402 x402 challenge; payment is done with an x402 client of your choice, then retry `GET /api/quote` with `PAYMENT-SIGNATURE`.
- `clients/python` (`pip install rackcite`): stdlib-only (`urllib.request`) client with the same methods and unit tests (`python3 -m unittest`).
- `POST /mcp`: JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call`; tools: `gpu_catalog`, `preview_verdict`, `replay_example`, `quote_challenge`, `rackcite_fixing`, `rackcite_live`.

## Comparable-only ranking

Only rows matching the requested GPU, variant, and billing mode — with a
source URL and check time — are ranked in `quotes`, cheapest first.
Cheaper non-comparable rows appear only in `rejectedQuotes` with
`rejectionReasons` (for example `variant PCIe != SXM`), never mixed into
the ranking. `cheapestProvider` and `savingsVsMostExpensiveUsd` describe
the ranked set only.

Every row from `/api/quote` and `/api/replay` carries `sourceUrl`,
`checkedAt`, `sourceType`, `sourcePassage`, `sourcePassageKind`
(`provider-page`, `live-api-field`, or `curated-snapshot`), `snapshotHash`,
and `snapshotHashAlgorithm: "sha256"`. (`/api/preview` omits source/hash keys
and returns only the reduced cheapest row described above.) The hash is
the lowercase hex SHA-256 of the UTF-8 canonical string:

```text
provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage
```

where `priceCents` is the rounded integer cents of the hourly price.
Gateway-refreshed rows also carry `evidenceId`/`requestId` when present.

## Freshness

- **RunPod Secure/Community (live GraphQL):** for any catalog variant with
  `runpod_id`, RackCite queries `gpuTypes { id secureCloud communityCloud
  securePrice communityPrice }` (5s timeout). It emits `RunPod Secure` only when
  `secureCloud == true && securePrice > 0` and `RunPod Community` only when
  `communityCloud == true && communityPrice > 0` (placeholder prices on
  cloud-disabled tiers are never emitted). Fallback on failure: gateway rows
  (where present) or curated RunPod rows in `data/quotes.json`.
- **Vast.ai (live bundles API):** for any catalog variant with `vast_name`,
  `GET https://console.vast.ai/api/v0/bundles/?q=<percent-encoded JSON>` (no API
  key, 5s timeout) queries `verified=true`, `rentable=true`, `num_gpus=1`,
  `gpu_name` exact, ordered by `dph_total` ascending. Offers are filtered to
  `gpu_ram` (MB) within **92%..108%** of `memory_gb * 1024` (rejecting modded
  48GB RTX 4090s and wrong-memory A100 SXM4 listings). The cheapest passing offer
  is emitted as `Vast.ai` with exact `dph_total` (`sourceType: "live-api"`,
  `sourcePassageKind: "live-api-field"`, passage `offers[id=...].dph_total = ...`).
  It is the cheapest verified marketplace listing at check time (host varies),
  **not a typical rate**. Fail-soft to gateway/curated Vast.ai rows on failure
  or no passing offer.
- **Overlay key:** gateway-refreshed rows, live RunPod rows, and live Vast.ai rows
  all overlay/replace existing rows only when `provider + gpu + variant + billing`
  match (case-insensitive). Unreturned RunPod tiers or non-matching rows are not
  dropped by live refresh.
- **Lambda / research gateway:** Lambda rows are curated `lambda.com/pricing`
  snapshots (listed above), except Lambda H100 SXM and Vast.ai typical rates can
  also be refreshed via the research gateway every 6 hours when configured
  (`sourceType: "gateway-evidence"`).
- **Hyperstack / Shadeform:** curated snapshots only (no live fetch), exact 1x
  on-demand variant rows checked 2026-12-24, overlayable only on matching
  `provider + gpu + variant + billing`; per-provider freshness counts and dates
  are derived at request time in `/status` `providers` and on `/`, `/docs`, and
  `/accuracy`.
- `/api/replay` is a fixed H100 SXM example snapshot checked 2026-12-24, labelled
  `example: true` — it is not a live quote and is unchanged.
- Always confirm current rates and availability on each `sourceUrl`
  before renting. Totals cover GPU time only.

## Receipts negotiation

`GET /receipts` returns the HTML page only when `Accept` contains
`text/html` and not `application/json` (i.e. browsers). API clients
(including `curl` defaults) keep receiving the original JSON contract
`{"receipts":[...]}`. `?format=json` forces JSON, `?format=html` forces
HTML, and `GET /api/receipts` always returns JSON. Receipts include
settled rows and settlement attempts (`status` field) for reconciliation.
The mainnet receipt list was empty when observed on 2026-12-24 — check
`/receipts` for its current state; no mainnet payment is claimed here. One testnet-only settle (Monad testnet `eip155:10143`) proved
the paid flow; see `/receipts` and the README for the labelled proof.

## 402 Index domain verification

`GET /.well-known/402index-verify.txt` serves the public 402 Index domain
verification hash as the entire body with `Content-Type: text/plain;
charset=utf-8` (default built-in hash; optional `402INDEX_VERIFY_HASH`
override). Unknown `/.well-known/*` paths return `404 not_found`. The raw
verification token is never committed, logged, or reported.

## Pricing and price-alert waitlist

`GET /pricing` renders the honest tiers: free limited preview, full verdict
0.02 USDC per call via x402 (pay-per-call, no subscription, no checkout), and
price alerts as a waitlist (not live yet).

`POST /api/waitlist` accepts JSON or form-encoded `email`, `intent`
(`price_alert`, default), and optional `gpu`/`variant`/`provider` context.
Emails are validated server-side, rate limited per IP (5 requests / 10
minutes, `429` + `Retry-After: 60`), and stored append-only as JSONL in
`WAITLIST_FILE` (default `data/waitlist.jsonl`, mode `0600`). Duplicate
email+context returns `200 {ok:true, alreadyRegistered:true}` without
appending. There is no GET listing endpoint (405) and emails are never logged.
The dashboard watchlist links to the same endpoint with the watchlist item's
`gpu`/`variant` as context, with copy stating alerts are not live yet.

PostHog analytics is env-gated by `POSTHOG_API_KEY` / `POSTHOG_HOST` (names
only; no key is present in the current deployment, so `/status` reports
`pending-key` and capture is a no-op). `pricing_view` and `waitlist_join`
events contain no email or PII and are only sent when the placeholder is set.

## Verdict accuracy (`/accuracy`, `GET /api/verdict-accuracy`)

Distinct from `GET /api/accuracy` (inference parser/model accuracy). A periodic
job (interval `VERDICT_ACCURACY_INTERVAL_SECS`, default 3600, min 60) snapshots
the quoted cheapest comparable verdict for all 50 catalog variants at 168h
on-demand and later rechecks the same queries, recording `stillHolds` (same
provider still cheapest at the same price) and `priceDeltaUsd` (recheck price
minus quoted price). Variants with no comparable quote at snapshot time are not
snapshotted (never invented). Earlier history covers only H100 SXM on-demand
168h and remains valid and counted; `scope.firstFullScopeAt` is derived from
stored records (null until a non-legacy snapshot exists). Records are
append-only and SHA-256 hash-chained (`prevHash` + canonical record), persisted
to `VERDICT_ACCURACY_FILE` (default `data/verdict-accuracy.json`), up to 4000
entries (~40 hours at 50 variants/hour). History starts from zero with no
backfill; `GET /api/verdict-accuracy` returns `accuracy: null` and an empty
`records` array until the first real snapshot/recheck pair exists, and
`/accuracy` shows the same honest empty state. `chainValid` reports hash-chain
verification. Additive summary fields: `pendingSnapshotCount`,
`resolvedSnapshotCount`, `smallSample` (n<5), `scope`, `byVariant[]` (all 50
catalog pairs, zeros when no records), and `byProvider[]` (counts only where
logged snapshot/recheck pairs support it; `accuracy: null` with n=0 shows "not
enough resolved snapshots yet"). Every percentage is accompanied by n.

## Accuracy honesty

`GET /api/accuracy` reports a deterministic string-parser baseline over
8 human-labelled lines (`isModelAccuracy: false`). Fortytwo and Z.ai model
accuracy is `null` with `status: "pending-approval"` until keys exist and
real model outputs are scored. An OpenAI-compatible inference provider
(`INFERENCE_API_KEY`, default base `https://api.hub.sybil.com/v1`, default
model `deepseek-ai/DeepSeek-V4.1-Flash-1214`, used independently for both
passes) is env-gated; its `model.inference.modelAccuracy` also stays `null`
until `scripts/measure-inference.py` scores outputs into
`data/model-accuracy.json` (embedded at compile time). Model numbers are
never fabricated, and inference passes are not wired into quote pricing.

## Inference passes

`GET /status` reports `inference.passes` for the independent extractor and
exception-transcriber passes: Fortytwo (`FORTYTWO_API_KEY`), Z.ai
(`ZAI_API_KEY`), and the OpenAI-compatible inference provider
(`INFERENCE_API_KEY`, `INFERENCE_BASE_URL`, `INFERENCE_MODEL`,
`INFERENCE_PROVIDER`). A missing key yields `pending-approval` with zero
network calls; status exposes variable names and defaults only, never key
values.

## Perks status honesty

`GET /status` reports environment-presence labels only:
`configured`, `public-fallback` (QuickNode/Alchemy public Monad RPC),
`pending-approval` (Fortytwo, Z.ai, inference provider, Chainstack),
`pending-key` (PostHog analytics), and research-gateway `configured` with
refresh interval and latest evidence attempts. No perk credit or approval is
claimed active.

## Error codes

| HTTP | `error` | Meaning |
| --- | --- | --- |
| `400` | `invalid_parameters` | Bad/duplicate quote parameters (incl. `spot`/`reserved` billing) |
| `400` | `invalid_payment_signature` | Malformed `PAYMENT-SIGNATURE` header |
| `400` | `unsupported_network` | Payment payload network is missing or not eip155:143 / eip155:8453 |
| `400` | `payment_requirements_mismatch` | Payload x402Version/type/network/scheme/asset/amount/payTo/EIP-712 extra does not match selected rail |
| `409` | `payment_replay_detected` | Payment payload already settled or in flight on the same network (no second settlement) |
| `401` | `invalid_api_key` | Presented `X-API-Key`/Bearer key is unknown or revoked |
| `401` | `unauthorized` | Wrong/missing admin token on `POST /admin/refresh-snapshot` |
| `402` | `Payment required` | x402 challenge, or verify/settle failure (fails closed) |
| `403` | HTML | Missing/invalid CSRF token on a POST form |
| `404` | `not_found` | Unknown route |
| `409` | HTML | Duplicate email on signup (generic message) |
| `429` | HTML | Login/signup rate limit exceeded (generic message) |
| `500` | `receipts_unavailable` | Receipts store could not be read |
| `500` | `fixing_unavailable` | Fixing store could not be read |
| `400` | `invalid_email` | `POST /api/waitlist` email failed server-side validation |
| `400` | `invalid_context` | `POST /api/waitlist` gpu/variant/provider context invalid or too long |
| `400` | `invalid_intent` | `POST /api/waitlist` intent other than `price_alert` |
| `429` | `rate_limited` | Waitlist per-IP rate limit (5 / 10 min) exceeded |
| `500` | `waitlist_unavailable` | Waitlist store could not append the record |
| `500` | `verdict_accuracy_unavailable` | Verdict accuracy log could not be read |
| `503` | `admin_not_configured` | `SNAPSHOT_ADMIN_TOKEN` is not set |
