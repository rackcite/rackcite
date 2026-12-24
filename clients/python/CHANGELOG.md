# Changelog

## 0.1.0

- Initial public release of the `rackcite` Python client.
- Stdlib-only client (`urllib.request`) with `catalog`, `preview`, `replay`,
  `fixing`, `fixing_history`, `live_feed`, `quote_challenge`, and `mcp`.
- `quote_challenge()` parses the unpaid HTTP 402 x402 challenge; payment signing
  stays in an x402 client of your choice.
- `RackCiteError` exposes HTTP `status` and parsed `body`.
