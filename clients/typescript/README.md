# RackCite TypeScript client

Dependency-free, typed client for the RackCite API, published to npm as
`rackcite`.

## Install

```bash
npm install rackcite
```

Requires Node.js 18+ (global `fetch`).

## Build / typecheck (from this repository)

```bash
cd clients/typescript
npm install --save-dev typescript
npm run typecheck   # tsc -p tsconfig.json --noEmit
npm run build       # emit dist/
```

## Usage

```ts
import { RackCiteClient } from "rackcite";

const client = new RackCiteClient({
  baseUrl: "https://rackcite.sieralabs.com",
  // Optional: links usage to your account. Never bypasses x402 payment.
  apiKey: process.env.RACKCITE_API_KEY,
});

const catalog = await client.catalog();          // 39 models / 50 variants
const preview = await client.preview({ gpu: "H100", variant: "SXM", hours: 168 });
console.log(preview.verdict.cheapestProvider, preview.verdict.pricePerHourUsd);

const live = await client.liveFeed();            // poll every 15s while visible
console.log(live.ticker.length, live.counters);

const fixing = await client.fixing();            // latest + chainValid
const history = await client.fixingHistory(50);  // dated rows
```

### Runnable example

`examples/preview.mjs` imports the package by name and prints the free preview
verdict. Build first, then run it from `clients/typescript` (Node resolves the
package's own `exports` to `dist/index.js`):

```bash
cd clients/typescript
npm install --no-save typescript
npm run build
node examples/preview.mjs
```

### Unpaid quote challenge (x402)

`quoteChallenge()` calls `GET /api/quote` without a payment header and returns
the parsed HTTP 402 challenge (`accepts`, `resource`, and the decoded
`PAYMENT-REQUIRED` header). Payment is performed by an x402 client of your
choice: sign the exact-scheme payment (0.02 USDC on Monad `eip155:143`), then
retry the same `GET /api/quote?...` URL with `PAYMENT-SIGNATURE` set to the
base64-encoded payment payload. This client intentionally does not hold wallet
keys or sign payments.

```ts
const challenge = await client.quoteChallenge({ gpu: "H100", variant: "SXM", hours: 168 });
console.log(challenge.status, challenge.accepts);
// Hand `challenge` to your x402 payment client, then fetch /api/quote with
// PAYMENT-SIGNATURE and read the full sourced comparison + receipt.
```

### MCP

```ts
const list = await client.mcp("tools/list");
const fixingTool = await client.mcp("tools/call", { name: "rackcite_fixing", arguments: { limit: 5 } });
```

## Errors

Non-2xx responses (other than the expected 402 from `quoteChallenge`) throw
`RackCiteError` with `status` and parsed `body`.
