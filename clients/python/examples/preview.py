"""Runnable example: prints the free limited preview verdict."""

import os
import sys
from pathlib import Path

# Allow running from a checkout without installing the package first.
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from rackcite_client import RackCiteClient  # noqa: E402


def main() -> None:
    client = RackCiteClient(
        base_url=os.environ.get("RACKCITE_BASE_URL", "https://rackcite.sieralabs.com")
    )
    preview = client.preview(gpu="H100", variant="SXM", hours=168)
    verdict = preview["verdict"]
    print(
        "cheapest: {} at {} USD/hour (total {} USD for {}h, {} comparable quotes checked)".format(
            verdict["cheapestProvider"] or "none",
            verdict["pricePerHourUsd"] if verdict["pricePerHourUsd"] is not None else "n/a",
            verdict["totalUsd"] if verdict["totalUsd"] is not None else "n/a",
            preview["hours"],
            verdict["quoteCount"],
        )
    )


if __name__ == "__main__":
    main()
