// Runnable example: prints the free limited preview verdict.
// Build the package first (`npm run build`), then run from clients/typescript:
//   node examples/preview.mjs
import { RackCiteClient } from "rackcite";

const client = new RackCiteClient({
  baseUrl: process.env.RACKCITE_BASE_URL ?? "https://rackcite.sieralabs.com",
});

const preview = await client.preview({ gpu: "H100", variant: "SXM", hours: 168 });
const { verdict } = preview;
console.log(
  `cheapest: ${verdict.cheapestProvider ?? "none"} at ` +
    `${verdict.pricePerHourUsd ?? "n/a"} USD/hour ` +
    `(total ${verdict.totalUsd ?? "n/a"} USD for ${preview.hours}h, ` +
    `${verdict.quoteCount} comparable quotes checked)`,
);
