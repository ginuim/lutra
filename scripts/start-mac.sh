#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

echo "Building lutra-daemon (--stdio bridge)..."
cargo build -p lutra-daemon --target-dir target

echo "Compiling native macOS AppKit UI..."
mkdir -p target/mac/module-cache
swiftc -O -module-cache-path target/mac/module-cache -framework AppKit -framework CoreGraphics macos/LutraMac.swift -o target/mac/LutraMac

echo "Launching Lutra macOS window..."
exec "$ROOT_DIR/target/mac/LutraMac" "$ROOT_DIR/target/debug/lutra-daemon" "$ROOT_DIR/data/lutra.ltrd" "$@"
