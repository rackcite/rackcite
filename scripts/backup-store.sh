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
for name in accounts.json fixing.json snapshot.json receipts.json; do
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
  echo "error: none of accounts.json, fixing.json, snapshot.json, receipts.json found in $DATA_DIR" >&2
  exit 1
fi

mkdir -p "$BACKUP_DIR"
chmod 700 "$BACKUP_DIR" 2>/dev/null || true

timestamp="$(date -u +%Y%m%d-%H%M%S)"
tmp_archive="$(mktemp "$BACKUP_DIR/.rackcite-store-$timestamp.XXXXXX")"
tmp_sidecar=""
cleanup() {
  rm -f -- "$tmp_archive" ${tmp_sidecar:+"$tmp_sidecar"}
}
trap cleanup EXIT

tar -czf "$tmp_archive" -C "$DATA_DIR" "${files[@]}"
chmod 600 "$tmp_archive"

hash="$(sha256sum "$tmp_archive" | awk '{print $1}')"

# Atomic no-clobber publish within the backup directory (same filesystem).
publish_noclobber() {
  local src="$1" dst="$2"
  ln -- "$src" "$dst" 2>/dev/null
}

index=0
while :; do
  if (( index == 0 )); then
    archive="$BACKUP_DIR/rackcite-store-$timestamp.tar.gz"
  else
    archive="$BACKUP_DIR/rackcite-store-$timestamp-$index.tar.gz"
  fi
  sidecar="$archive.sha256"
  if [[ -e "$archive" || -e "$sidecar" ]]; then
    index=$((index + 1))
    continue
  fi
  if ! publish_noclobber "$tmp_archive" "$archive"; then
    index=$((index + 1))
    continue
  fi

  tmp_sidecar="$(mktemp "$BACKUP_DIR/.rackcite-store-$timestamp.XXXXXX")"
  printf '%s  %s\n' "$hash" "$(basename "$archive")" > "$tmp_sidecar"
  chmod 600 "$tmp_sidecar"
  if publish_noclobber "$tmp_sidecar" "$sidecar"; then
    rm -f -- "$tmp_sidecar"
    tmp_sidecar=""
    break
  fi
  # Sidecar appeared concurrently: remove our archive and retry with a suffix.
  rm -f -- "$archive" "$tmp_sidecar"
  tmp_sidecar=""
  index=$((index + 1))
done
rm -f -- "$tmp_archive"

# Retention: prune only our own backup pattern older than the retention window.
find "$BACKUP_DIR" -maxdepth 1 -type f -name 'rackcite-store-*.tar.gz' -mtime +"$RETENTION_DAYS" -print0 |
  while IFS= read -r -d '' old; do
    rm -f -- "$old" "$old.sha256"
  done
find "$BACKUP_DIR" -maxdepth 1 -type f -name 'rackcite-store-*.tar.gz.sha256' -mtime +"$RETENTION_DAYS" -delete

echo "backup: $archive"
echo "sha256: $hash"
