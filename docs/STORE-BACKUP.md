# Store backup and restore

RackCite keeps its durable state in four file-backed JSON stores. They are
single-instance stores: writes are atomic (temp file in the same directory plus
rename), but only one RackCite process should write to a given store at a time.
Stop the service before a real restore so no write races the copy.

## What is stored

| File | Purpose |
| --- | --- |
| `accounts.json` | Accounts, hashed sessions/API keys, watchlist, usage counters, quote history |
| `fixing.json` | Hash-chained fixing snapshots (`/api/fixing`, `/fixing`) |
| `snapshot.json` | Research-gateway refreshed quote snapshot |
| `receipts.json` | Settled x402 receipts and reconciliation attempts |

Backups only include whichever of these files exist; at least one must exist.
Every file is validated as JSON before it is archived.

## Backup

```bash
RACKCITE_DATA_DIR=/root/rackcite-data \
RACKCITE_BACKUP_DIR=/root/backups/rackcite \
RACKCITE_BACKUP_RETENTION_DAYS=14 \
scripts/backup-store.sh
```

Defaults: `RACKCITE_DATA_DIR=/root/rackcite-data`,
`RACKCITE_BACKUP_DIR=/root/backups/rackcite`,
`RACKCITE_BACKUP_RETENTION_DAYS=14`.

The script writes `rackcite-store-YYYYmmdd-HHMMSS.tar.gz` plus a `.sha256`
sidecar (both mode `600`), prunes only its own `rackcite-store-*` archives older
than the retention window, and prints the backup path and SHA-256. Archives are
built under a temporary name in the backup directory and published with a
no-clobber move only after the archive and sidecar are complete; an existing
backup or sidecar is never overwritten, and a collision picks a suffixed
`-1`, `-2`, ... name instead.

## systemd service and timer (daily)

Install the scripts under `/opt/rackcite/scripts/` (adjust paths if needed).

`/etc/systemd/system/rackcite-backup.service`:

```ini
[Unit]
Description=RackCite store backup
After=local-fs.target

[Service]
Type=oneshot
Environment=RACKCITE_DATA_DIR=/root/rackcite-data
Environment=RACKCITE_BACKUP_DIR=/root/backups/rackcite
Environment=RACKCITE_BACKUP_RETENTION_DAYS=14
ExecStart=/opt/rackcite/scripts/backup-store.sh
```

`/etc/systemd/system/rackcite-backup.timer`:

```ini
[Unit]
Description=Daily RackCite store backup

[Timer]
OnCalendar=daily
Persistent=true
Unit=rackcite-backup.service

[Install]
WantedBy=timers.target
```

Enable and test:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now rackcite-backup.timer
sudo systemctl start rackcite-backup.service
systemctl list-timers rackcite-backup.timer
```

## Restore drill

Always drill into a temporary directory first — never restore over live data
during a drill.

```bash
BACKUP=/root/backups/rackcite/rackcite-store-YYYYmmdd-HHMMSS.tar.gz
DRILL=/tmp/rackcite-restore-drill
rm -rf "$DRILL"

# Verifies the .sha256 sidecar (if present), validates JSON, copies mode 600.
scripts/restore-store.sh "$BACKUP" "$DRILL"

# Validate each restored JSON file.
for f in accounts.json fixing.json snapshot.json receipts.json; do
  [ -f "$DRILL/$f" ] && python3 -m json.tool "$DRILL/$f" > /dev/null && echo "$f: valid JSON"
done

# Validate the fixing chain either by pointing a local server at the drill copy:
#   FIXING_FILE="$DRILL/fixing.json" PORT=4099 cargo run --release
#   curl -s http://localhost:4099/api/fixing | jq '.chainValid, .count'
# or by checking each entry's prevHash against the previous entry's hash.
# fixing.json is a JSON array of {id, recordedAt, rows, prevHash, hash}. The
# 500-entry cap trims the oldest entries, so the first retained entry is exempt
# from the genesis check (its prevHash may reference a trimmed predecessor).
python3 - "$DRILL/fixing.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as fh:
    entries = json.load(fh)
if not isinstance(entries, list):
    raise SystemExit("fixing.json must be a JSON array of fixing entries")
for i, entry in enumerate(entries):
    if not isinstance(entry, dict):
        raise SystemExit(f"fixing entry {i} is not an object")
    prev_hash = entry.get("prevHash")
    entry_hash = entry.get("hash")
    if not isinstance(prev_hash, str) or not isinstance(entry_hash, str):
        raise SystemExit(f"fixing entry {i} missing string prevHash/hash")
    if i > 0:
        previous_hash = entries[i - 1].get("hash")
        if prev_hash != previous_hash:
            raise SystemExit(
                f"fixing entry {i} prevHash {prev_hash!r} != previous hash {previous_hash!r}"
            )
print(f"fixing.json: {len(entries)} entry(ies), chain linkage valid")
PY
```

A non-empty target is refused unless `--force` is passed. The target directory
must always be given explicitly. With `--force`, restore also removes any of the
four managed files (`accounts.json`, `fixing.json`, `snapshot.json`,
`receipts.json`) that are absent from the archive, so the restored target
reproduces the backup exactly instead of keeping stale extra stores.

## Real restore

```bash
sudo systemctl stop rackcite
scripts/restore-store.sh "$BACKUP" /root/rackcite-data --force
sudo chown -R rackcite:rackcite /root/rackcite-data   # if the service runs as rackcite
sudo systemctl start rackcite
curl -s http://localhost:4020/api/fixing | jq '.chainValid'
```

Confirm `accounts.json` still loads (login/dashboard) and `/api/fixing` reports
`chainValid: true`.

## Retention

`RACKCITE_BACKUP_RETENTION_DAYS` defaults to `14`. On each successful backup,
archives matching `rackcite-store-*.tar.gz` (and their `.sha256` sidecars) older
than that many days are removed. No other files in the backup directory are
touched.
