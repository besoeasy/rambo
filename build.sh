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

# Version scheme: X.YYMM.Z
#   X    = manual major (MAJOR env, currently 0)
#   YYMM = UTC year/month (e.g. 2026-12 -> 2612)
#   Z    = UTC minutes since the start of the month
if [ -z "${RAMBO_VERSION:-}" ]; then
  MAJOR="${MAJOR:-0}"
  if ! [[ "$MAJOR" =~ ^[0-9]+$ ]]; then
    echo "build.sh: MAJOR must be numeric: $MAJOR" >&2
    exit 2
  fi
  read -r year month day hour minute <<< "$(date -u '+%y %m %d %H %M')"
  year=$((10#$year))
  month=$((10#$month))
  day=$((10#$day))
  hour=$((10#$hour))
  minute=$((10#$minute))
  yymm=$((year * 100 + month))
  z=$(((day - 1) * 1440 + hour * 60 + minute))
  RAMBO_VERSION="${MAJOR}.${yymm}.${z}"
fi
if ! [[ "$RAMBO_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "build.sh: invalid RAMBO_VERSION: $RAMBO_VERSION" >&2
  exit 2
fi
export RAMBO_VERSION

echo "== Building rambo $RAMBO_VERSION ($MODE) $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
cargo "${ARGS[@]}"

BIN="$ROOT/$BIN_DIR/rambo"
if [ -x "$BIN" ]; then
  echo "== Built: $BIN"
  ls -lh "$BIN"
else
  echo "error: expected binary not found at $BIN" >&2
  exit 1
fi
