# RackCite API

Base URL (live): `https://rackcite.sieralabs.com`

Machine-readable spec: [`GET /openapi.json`](https://rackcite.sieralabs.com/openapi.json).
Human docs page: [`GET /docs`](https://rackcite.sieralabs.com/docs).

Before an agent rents an H100, RackCite tells it which comparable quote is
cheapest right now — same variant, same billing mode, every row sourced and
timestamped — for 0.02 USDC via x402 on Monad. "Right now" means the latest
available sourced rows (live RunPod attempt, gateway evidence, or curated
snapshot); check each row's `checkedAt` before renting.

## Endpoints

| Method | Path | Payment | Description |
| --- | --- | --- | --- |
| `GET` | `/` | Free | Landing page with the example verdict and cited price table |
| `GET` | `/dashboard` | Free | Preview console (redacted preview, paid-quote panel, status summary) |
| `GET` | `/partials/preview` | Free | HTML fragment of the redacted preview result (used by the dashboard) |
| `GET` | `/receipts` | Free | Receipts page for browsers; JSON for API clients (see negotiation below) |
| `GET` | `/api/receipts` | Free | Always JSON: `{"receipts":[...]}` |
| `GET` | `/perks` | Free | Provider/perk status page (honest pending/fallback labels) |
| `GET` | `/docs` | Free | Human-readable API documentation |
| `GET` | `/health` | Free | `{"ok":true,"service":"rackcite"}` |
| `GET` | `/api/preview` | Free | Redacted sample comparison (no exact prices or passages) |
| `GET` | `/api/replay` | Free | Deterministic example with exact passages, hashes, rejected rows |
| `GET` | `/api/quote` | x402 0.02 USDC | Current sourced comparable comparison + settlement receipt |
| `GET` | `/status` | Free | Perk, RPC, inference, analytics, and research-gateway status (env presence only) |
| `GET` | `/api/accuracy` | Free | Deterministic-baseline accuracy report; model accuracy not measured yet |
| `GET` | `/openapi.json` | Free | OpenAPI 3.1 document |
| `POST` | `/admin/refresh-snapshot` | Admin token | Refresh Lambda/Vast.ai snapshot rows via the research gateway (fail-soft) |

## Quote parameters

Used by `/api/preview`, `/api/quote`, `/dashboard`, and `/partials/preview`:

| Parameter | Values | Default | Notes |
| --- | --- | --- | --- |
| `gpu` | `H100` | `H100` | Only H100 is sourced today |
| `hours` | integer `1..=8760` | `168` | Totals are `pricePerHourUsd × hours` |
| `variant` | `SXM`, `PCIe` | `SXM` | Only matching variants are ranked |
| `billing` | `on-demand` | `on-demand` | `spot`/`reserved` return `400` until comparable rows are sourced, so payment never settles for an empty comparison |

Duplicate parameters are rejected. Invalid values return
`400 {"error":"invalid_parameters","message":"..."}` before any payment step.

## x402 flow (`exact`, Monad mainnet)

Constants: network `eip155:143`, USDC asset
`0x754704Bc059F8C67012fEd69BC8A327a5aafb603` (6 decimals), EIP-712 domain
`name: "USDC"`, `version: "2"`, price `20000` atomic units = `0.02 USDC`,
`maxTimeoutSeconds: 300`.

1. Unpaid `GET /api/quote?...` returns HTTP `402` with a base64
   `PAYMENT-REQUIRED` header and the same x402 v2 JSON in the body.
2. Sign the requirements with an x402 client and retry with
   `PAYMENT-SIGNATURE: base64(JSON.stringify(paymentPayload))`.
3. The server verifies, then settles, through the configured facilitator.
   It fails closed: any verify/settle failure returns another `402` and no
   quote data. A settlement attempt is recorded first so an unknown outcome
   can be reconciled via `/receipts` — do not pay again before checking.
4. On success the body is the comparison JSON plus a `receipt` object, and
   `PAYMENT-RESPONSE` carries the base64 settle result.

```bash
BASE=https://rackcite.sieralabs.com

curl -s "$BASE/api/preview?gpu=H100&hours=168&variant=SXM&billing=on-demand"
curl -s "$BASE/api/replay"
curl -i -s "$BASE/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand"   # 402 challenge
curl -s "$BASE/api/receipts"
curl -s "$BASE/status"
curl -s "$BASE/api/accuracy"
```

## Comparable-only ranking

Only rows matching the requested GPU, variant, and billing mode — with a
source URL and check time — are ranked in `quotes`, cheapest first.
Cheaper non-comparable rows appear only in `rejectedQuotes` with
`rejectionReasons` (for example `variant PCIe != SXM`), never mixed into
the ranking. `cheapestProvider` and `savingsVsMostExpensiveUsd` describe
the ranked set only.

Every row carries `sourceUrl`, `checkedAt`, `sourceType`, `sourcePassage`,
`sourcePassageKind` (`provider-page`, `live-api-field`, `curated-snapshot`,
or `redacted` in preview), `snapshotHash`, and `snapshotHashAlgorithm:
"sha256"`. The hash is the lowercase hex SHA-256 of the UTF-8 canonical
string:

```text
provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage
```

where `priceCents` is the rounded integer cents of the hourly price.
Gateway-refreshed rows also carry `evidenceId`/`requestId` when present.

## Freshness

- RunPod Secure/Community: live public GraphQL pricing is attempted per
  paid request (short timeout); curated snapshot fallback on failure.
- Lambda H100 SXM and Vast.ai typical rates: refreshed through the
  research gateway every 6 hours when configured (evidence-backed rows,
  `sourceType: "gateway-evidence"`); otherwise curated snapshot rows.
- `/api/replay` is a fixed example snapshot checked 2026-12-24, labelled
  `example: true` — it is not a live quote.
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

## Accuracy honesty

`GET /api/accuracy` reports a deterministic string-parser baseline over
8 human-labelled lines (`isModelAccuracy: false`). Fortytwo/Z.ai model
accuracy is `null` with `status: "pending-approval"` until keys exist and
real model outputs are scored. Model numbers are never fabricated, and
inference passes are not wired into quote pricing.

## Perks status honesty

`GET /status` and `/perks` report environment-presence labels only:
`configured`, `public-fallback` (QuickNode/Alchemy public Monad RPC),
`pending-approval` (Fortytwo, Z.ai, Chainstack), `pending-key` (PostHog
analytics), and research-gateway `configured` with refresh interval and
latest evidence attempts. No perk credit or approval is claimed active.

## Error codes

| HTTP | `error` | Meaning |
| --- | --- | --- |
| `400` | `invalid_parameters` | Bad/duplicate quote parameters (incl. `spot`/`reserved` billing) |
| `400` | `invalid_payment_signature` | Malformed `PAYMENT-SIGNATURE` header |
| `401` | `unauthorized` | Wrong/missing admin token on `POST /admin/refresh-snapshot` |
| `402` | `Payment required` | x402 challenge, or verify/settle failure (fails closed) |
| `404` | `not_found` | Unknown route |
| `500` | `receipts_unavailable` | Receipts store could not be read |
| `503` | `admin_not_configured` | `SNAPSHOT_ADMIN_TOKEN` is not set |
