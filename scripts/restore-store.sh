#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: $0 <backup.tar.gz> <target-dir> [--force]" >&2
}

if [[ $# -lt 2 || $# -gt 3 ]]; then
  usage
  exit 2
fi

archive="$1"
target="$2"
force=0
if [[ $# -eq 3 ]]; then
  if [[ "$3" == "--force" ]]; then
    force=1
  else
    echo "error: unknown option: $3" >&2
    usage
    exit 2
  fi
fi

if [[ -z "$target" ]]; then
  echo "error: target directory must be given explicitly" >&2
  exit 1
fi

if [[ ! -f "$archive" ]]; then
  echo "error: backup file not found: $archive" >&2
  exit 1
fi

sidecar="$archive.sha256"
if [[ -f "$sidecar" ]]; then
  expected="$(awk '{print $1; exit}' "$sidecar")"
  actual="$(sha256sum "$archive" | awk '{print $1}')"
  if [[ -z "$expected" || "$expected" != "$actual" ]]; then
    echo "error: sha256 mismatch for $archive (expected '$expected', got '$actual')" >&2
    exit 1
  fi
fi

tmp="$(mktemp -d)"
cleanup() {
  rm -rf -- "$tmp"
}
trap cleanup EXIT

tar -xzf "$archive" -C "$tmp"

restored=()
for name in accounts.json fixing.json snapshot.json receipts.json; do
  path="$tmp/$name"
  if [[ -f "$path" ]]; then
    if ! python3 -c 'import json, sys; json.load(open(sys.argv[1], encoding="utf-8"))' "$path"; then
      echo "error: invalid JSON in archived $name; refusing to restore" >&2
      exit 1
    fi
    restored+=("$name")
  fi
done

if (( ${#restored[@]} == 0 )); then
  echo "error: archive contains none of accounts.json, fixing.json, snapshot.json, receipts.json" >&2
  exit 1
fi

if [[ -d "$target" ]]; then
  if [[ -n "$(ls -A "$target")" ]] && (( force == 0 )); then
    echo "error: target directory is non-empty: $target (use --force to overwrite)" >&2
    exit 1
  fi
elif [[ -e "$target" ]]; then
  echo "error: target path exists and is not a directory: $target" >&2
  exit 1
else
  mkdir -p "$target"
fi

mkdir -p "$target"
chmod 700 "$target" 2>/dev/null || true

removed=()
if (( force == 1 )); then
  for name in accounts.json fixing.json snapshot.json receipts.json; do
    present=0
    for restored_name in "${restored[@]}"; do
      if [[ "$restored_name" == "$name" ]]; then
        present=1
        break
      fi
    done
    if (( present == 0 )) && [[ -e "$target/$name" ]]; then
      rm -f -- "$target/$name"
      removed+=("$name")
    fi
  done
fi

for name in "${restored[@]}"; do
  cp -- "$tmp/$name" "$target/$name"
  chmod 600 "$target/$name"
done

echo "restored ${#restored[@]} file(s) to $target:"
for name in "${restored[@]}"; do
  echo "  $name"
done
if (( ${#removed[@]} > 0 )); then
  echo "removed ${#removed[@]} managed file(s) absent from backup:"
  for name in "${removed[@]}"; do
    echo "  $name"
  done
fi
