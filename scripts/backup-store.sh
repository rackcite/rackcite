#!/usr/bin/env bash
set -euo pipefail

DATA_DIR="${RACKCITE_DATA_DIR:-/root/rackcite-data}"
BACKUP_DIR="${RACKCITE_BACKUP_DIR:-/root/backups/rackcite}"
RETENTION_DAYS="${RACKCITE_BACKUP_RETENTION_DAYS:-14}"

if ! [[ "$RETENTION_DAYS" =~ ^[0-9]+$ ]]; then
  echo "error: RACKCITE_BACKUP_RETENTION_DAYS must be a non-negative integer" >&2
  exit 1
fi

if [[ ! -d "$DATA_DIR" ]]; then
  echo "error: data directory not found: $DATA_DIR" >&2
  exit 1
fi

files=()
for name in accounts.json fixing.json snapshot.json; do
  path="$DATA_DIR/$name"
  if [[ -f "$path" ]]; then
    if ! python3 -c 'import json, sys; json.load(open(sys.argv[1], encoding="utf-8"))' "$path"; then
      echo "error: invalid JSON in $path; refusing to archive" >&2
      exit 1
    fi
    files+=("$name")
  fi
done

if (( ${#files[@]} == 0 )); then
  echo "error: none of accounts.json, fixing.json, snapshot.json found in $DATA_DIR" >&2
  exit 1
fi

mkdir -p "$BACKUP_DIR"
chmod 700 "$BACKUP_DIR" 2>/dev/null || true

timestamp="$(date -u +%Y%m%d-%H%M%S)"
archive="$BACKUP_DIR/rackcite-store-$timestamp.tar.gz"
tar -czf "$archive" -C "$DATA_DIR" "${files[@]}"
chmod 600 "$archive"

hash="$(sha256sum "$archive" | awk '{print $1}')"
sidecar="$archive.sha256"
printf '%s  %s\n' "$hash" "$(basename "$archive")" > "$sidecar"
chmod 600 "$sidecar"

# Retention: prune only our own backup pattern older than the retention window.
find "$BACKUP_DIR" -maxdepth 1 -type f -name 'rackcite-store-*.tar.gz' -mtime +"$RETENTION_DAYS" -print0 |
  while IFS= read -r -d '' old; do
    rm -f -- "$old" "$old.sha256"
  done
find "$BACKUP_DIR" -maxdepth 1 -type f -name 'rackcite-store-*.tar.gz.sha256' -mtime +"$RETENTION_DAYS" -delete

echo "backup: $archive"
echo "sha256: $hash"
