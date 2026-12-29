#!/usr/bin/env bash
# Build the Rambo CLI binary.
#
# Usage:
#   ./build.sh            Release build -> target/release/rambo
#   ./build.sh --debug    Debug build   -> target/debug/rambo
#   ./build.sh --target X Build for target triple
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

MODE="release"
TARGET=""
while [ $# -gt 0 ]; do
  case "$1" in
    --debug) MODE="debug"; shift ;;
    --release) MODE="release"; shift ;;
    --target) TARGET="$2"; shift 2 ;;
    --target=*) TARGET="${1#*=}"; shift ;;
    -h|--help)
      sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
      exit 0 ;;
    *) echo "build.sh: unknown argument $1 (try --help)" >&2; exit 2 ;;
  esac
done

export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found in PATH — install Rust 1.85+ first: https://rustup.rs" >&2
  exit 1
fi

ARGS=(build -p rambo-cli)
if [ "$MODE" = "release" ]; then
  ARGS+=(--release)
  BIN_DIR="target/release"
else
  BIN_DIR="target/debug"
fi
if [ -n "$TARGET" ]; then
  ARGS+=(--target "$TARGET")
  BIN_DIR="target/$TARGET/$MODE"
fi

echo "== Building rambo ($MODE) $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
cargo "${ARGS[@]}"

BIN="$ROOT/$BIN_DIR/rambo"
if [ -x "$BIN" ]; then
  echo "== Built: $BIN"
  ls -lh "$BIN"
else
  echo "error: expected binary not found at $BIN" >&2
  exit 1
fi
