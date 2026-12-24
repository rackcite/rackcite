# Store backup and restore

RackCite keeps its durable state in three file-backed JSON stores. They are
single-instance stores: writes are atomic (temp file in the same directory plus
rename), but only one RackCite process should write to a given store at a time.
Stop the service before a real restore so no write races the copy.

## What is stored

| File | Purpose |
| --- | --- |
| `accounts.json` | Accounts, hashed sessions/API keys, watchlist, usage counters, quote history |
| `fixing.json` | Hash-chained fixing snapshots (`/api/fixing`, `/fixing`) |
| `snapshot.json` | Research-gateway refreshed quote snapshot |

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
than the retention window, and prints the backup path and SHA-256.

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
for f in accounts.json fixing.json snapshot.json; do
  [ -f "$DRILL/$f" ] && python3 -m json.tool "$DRILL/$f" > /dev/null && echo "$f: valid JSON"
done

# Validate the fixing chain either by pointing a local server at the drill copy:
#   FIXING_FILE="$DRILL/fixing.json" PORT=4099 cargo run --release
#   curl -s http://localhost:4099/api/fixing | jq '.chainValid, .count'
# or by checking the latest entry's hash chain with jq (each entry's prevHash
# must equal the previous entry's hash; genesis prevHash is 64 zeros).
jq '.entries? // .fixings? // .' "$DRILL/fixing.json" | head -n 40
```

A non-empty target is refused unless `--force` is passed. The target directory
must always be given explicitly.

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
