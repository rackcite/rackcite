# RackCite Python client

Stdlib-only Python 3 client (`urllib.request`) for the RackCite API. No
third-party dependencies.

## Install

```bash
pip install rackcite
```

Requires Python 3.9+.

## Run tests (from this repository)

```bash
cd clients/python
python3 -m unittest -v
```

## Usage

```python
from rackcite_client import RackCiteClient

client = RackCiteClient(
    base_url="https://rackcite.sieralabs.com",
    api_key=None,  # optional rc_live_... key; never bypasses x402 payment
)

print(client.catalog()["count"])
preview = client.preview(gpu="H100", variant="SXM", hours=168)
print(preview["verdict"]["cheapestProvider"], preview["verdict"]["pricePerHourUsd"])

live = client.live_feed()        # poll every 15s while visible
fixing = client.fixing()         # latest + chainValid
history = client.fixing_history(limit=50)
```

### Runnable example

```bash
cd clients/python
python3 examples/preview.py
```

### Unpaid quote challenge (x402)

`quote_challenge()` calls `GET /api/quote` unpaid and returns the parsed HTTP
402 challenge (`accepts`, `resource`, raw `paymentRequiredHeader`, decoded
`paymentRequired`). Pay with an x402 client of your choice (0.02 USDC on Monad
`eip155:143`), then retry the same URL with a `PAYMENT-SIGNATURE` header. This
client never holds wallet keys.

```python
challenge = client.quote_challenge(gpu="H100", variant="SXM", hours=168)
print(challenge["accepts"])
```

### MCP

```python
print(client.mcp("tools/list"))
print(client.mcp("tools/call", {"name": "rackcite_live", "arguments": {}}))
```

## Errors

Non-2xx responses (except the expected 402 in `quote_challenge`) raise
`RackCiteError` with `.status` and `.body`.
