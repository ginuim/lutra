#!/usr/bin/env bash
set -euo pipefail

# Offline build script: downloads open-source rime-ice (雾凇拼音, GPL-3.0)
# dictionaries during build time and compiles them into a single fast-loading
# binary `data/lutra.ltrd` file for 100% offline runtime use.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_DIR="$ROOT_DIR/data/rime-ice"
OUT_FILE="$ROOT_DIR/data/lutra.ltrd"

mkdir -p "$SRC_DIR"

BASE_URL="https://raw.githubusercontent.com/iDvel/rime-ice/main/cn_dicts"
FILES=("8105.dict.yaml" "base.dict.yaml")

for f in "${FILES[@]}"; do
  if [ ! -f "$SRC_DIR/$f" ]; then
    echo "Downloading rime-ice/$f ..."
    curl -fsSL "$BASE_URL/$f" -o "$SRC_DIR/$f"
  else
    echo "Using cached $SRC_DIR/$f"
  fi
done

echo "Compiling binary dictionary -> $OUT_FILE ..."
cargo run --release -p lutra-dict-builder -- \
  --output "$OUT_FILE" \
  --include-builtin \
  --min-freq 0 \
  --rime "$SRC_DIR/8105.dict.yaml" \
  --rime "$SRC_DIR/base.dict.yaml"
