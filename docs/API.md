# RackCite API

Base URL (live): `https://rackcite.sieralabs.com`

Machine-readable spec: [`GET /openapi.json`](https://rackcite.sieralabs.com/openapi.json).
Human docs page: [`GET /docs`](https://rackcite.sieralabs.com/docs).

Before an agent rents a GPU, RackCite tells it which comparable quote is
cheapest right now — same GPU, same variant, same billing mode, every row sourced
and timestamped — for 0.02 USDC via x402 on Monad. The catalog covers **39 GPU
models and 50 variants** (H100, H200, B200, A100, RTX 4090, and more). "Right now"
means the latest available sourced rows (live RunPod GraphQL and live Vast.ai
verified listings where mapped, gateway evidence, or curated Lambda snapshots);
check each row's `checkedAt` before renting.

## Endpoints

| Method | Path | Payment | Description |
| --- | --- | --- | --- |
| `GET` | `/` | Free | Landing page with the example verdict and cited price table |
| `GET` | `/dashboard` | Free | Preview console (real cheapest limited verdict, locked items list, paid-quote panel, status summary) |
| `GET` | `/partials/preview` | Free | HTML fragment of the real limited verdict (cheapest row only), locked list, and paid panel (used by the dashboard) |
| `GET` | `/receipts` | Free | Receipts page for browsers; JSON for API clients (see negotiation below) |
| `GET` | `/api/receipts` | Free | Always JSON: `{"receipts":[...]}` |
| `GET` | `/perks` | Free | Provider/perk status page (honest pending/fallback labels) |
| `GET` | `/docs` | Free | Human-readable API documentation |
| `GET` | `/health` | Free | `{"ok":true,"service":"rackcite"}` |
| `GET` | `/api/preview` | Free | Limited preview (`limited: true`): real cheapest comparable verdict and cheapest row only; full ranking, other prices, and source details locked |
| `GET` | `/api/replay` | Free | Deterministic H100 SXM example with exact passages, hashes, rejected rows |
| `GET` | `/api/catalog` | Free | GPU/variant catalog with memoryGb and mapped live providers (`{gpus, count, variantCount, notes}`) |
| `GET` | `/api/quote` | x402 0.02 USDC | Current sourced comparable comparison + settlement receipt |
| `GET` | `/status` | Free | Perk, RPC, inference, analytics, and research-gateway status (env presence only) |
| `GET` | `/api/accuracy` | Free | Deterministic-baseline accuracy report; model accuracy not measured yet |
| `GET` | `/openapi.json` | Free | OpenAPI 3.1 document |
| `POST` | `/admin/refresh-snapshot` | Admin token | Refresh Lambda/Vast.ai snapshot rows via the research gateway (fail-soft) |

## Quote parameters

Used by `/api/preview`, `/api/quote`, `/dashboard`, and `/partials/preview`:

| Parameter | Values | Default | Notes |
| --- | --- | --- | --- |
| `gpu` | Any of the 39 catalog GPUs (e.g. `H100`, `H200`, `B200`, `A100`, `RTX4090`, `MI300X`, `L40S`, `GH200`; full list via `GET /api/catalog`) | `H100` | Case-insensitive and normalized by stripping spaces/`-`/`_` (`rtx 4090`, `RTX-4090` → `RTX4090`); canonical GPU returned. Invalid → `400` listing all allowed GPUs |
| `hours` | integer `1..=8760` | `168` | Totals are `pricePerHourUsd × hours` |
| `variant` | Variants belonging to the selected `gpu` (`variants_for(gpu)`) | First catalog entry for `gpu` (`H100` → `SXM`, `A100` → `PCIe-80GB`, `RTX4090` → `standard`) | Only matching variants are ranked. Must match a variant of that GPU (`sxm-80gb` → `SXM-80GB`); mismatch (e.g. `gpu=RTX4090&variant=SXM`) → `400` listing allowed variants for that GPU |
| `billing` | `on-demand` | `on-demand` | `spot`/`reserved` return `400` until comparable rows are sourced, so payment never settles for an empty comparison |

Duplicate parameters are rejected. Invalid values return
`400 {"error":"invalid_parameters","message":"..."}` before any payment step.

## GPU catalog (`GET /api/catalog`)

Free JSON describing `src/catalog.rs` (verified 2026-12-24 against RunPod GraphQL
`gpuTypes` and the Vast.ai bundles API):

```json
{
  "gpus": [
    {
      "gpu": "H100",
      "variants": [
        { "variant": "SXM", "memoryGb": 80, "providers": ["RunPod Secure", "RunPod Community", "Vast.ai"] },
        { "variant": "NVL", "memoryGb": 94, "providers": ["RunPod Secure", "RunPod Community"] },
        { "variant": "PCIe", "memoryGb": 80, "providers": ["RunPod Secure", "RunPod Community", "Vast.ai"] }
      ]
    }
  ],
  "count": 39,
  "variantCount": 50
}
```

`providers` lists live API mappings only (`RunPod Secure`/`RunPod Community`
where `runpod_id` exists, `Vast.ai` where `vast_name` exists). Lambda is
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
`A10 standard`, `A100 PCIe-40GB`) are curated-only (Lambda rows above).
Variants/models with no sourced curated or live row return an empty `quotes`
array with `cheapestProvider: null` — RackCite never invents a price.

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
a fixed example with exact passages and hashes. `/dashboard` and
`/partials/preview` render this same limited verdict in HTML.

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
