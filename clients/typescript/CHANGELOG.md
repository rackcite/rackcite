# Changelog

## 0.1.0

- Initial public release of the `rackcite` TypeScript client.
- Typed, dependency-free methods: `catalog`, `preview`, `replay`, `fixing`,
  `fixingHistory`, `liveFeed`, `quoteChallenge`, and `mcp`.
- `quoteChallenge()` parses the unpaid HTTP 402 x402 challenge; payment signing
  stays in an x402 client of your choice.
- `RackCiteError` exposes HTTP `status` and parsed `body`.
