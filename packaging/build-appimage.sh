#!/usr/bin/env bash
# Build a Rambo AppImage for one architecture.
# Usage: packaging/build-appimage.sh [--arch x86_64|aarch64] [--skip-tools] [--fallback-host]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ARCH="${ARCH:-x86_64}"
SKIP_TOOLS=0
FALLBACK=()
while [ $# -gt 0 ]; do
  case "$1" in
    --arch) ARCH="$2"; shift 2 ;;
    --arch=*) ARCH="${1#*=}"; shift ;;
    --skip-tools) SKIP_TOOLS=1; shift ;;
    --fallback-host) FALLBACK=(--fallback-host); shift ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
case "$ARCH" in
  x86_64|amd64) ARCH=x86_64 ;;
  aarch64|arm64) ARCH=aarch64 ;;
  *) echo "unsupported arch: $ARCH" >&2; exit 2 ;;
esac
VERSION="$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')"
DIST="$ROOT/dist"
APPDIR="$DIST/AppDir-$ARCH"
CACHE="$ROOT/packaging/.cache"

echo "== Rambo AppImage build: $ARCH v$VERSION"
# 1. Binary (x86_64 release; cross builds set CARGO_TARGET_*_LINKER)
if [ "$ARCH" = "x86_64" ] || [ -z "${CARGO_BUILD_TARGET:-}" ]; then
  cargo build --release -p rambo-app
  BIN="target/release/rambo"
else
  cargo build --release -p rambo-app --target "$CARGO_BUILD_TARGET"
  BIN="target/${CARGO_BUILD_TARGET}/release/rambo"
fi
[ -x "$BIN" ] || { echo "binary missing: $BIN" >&2; exit 1; }

# 2. Stage AppDir
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib/rambo" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/scalable/apps"
cp "$BIN" "$APPDIR/usr/bin/rambo"
cp packaging/AppRun "$APPDIR/AppRun"
chmod +x "$APPDIR/AppRun"
cp packaging/rambo.desktop "$APPDIR/rambo.desktop"
cp packaging/rambo.desktop "$APPDIR/usr/share/applications/rambo.desktop"
cp packaging/rambo.svg "$APPDIR/rambo.svg"
cp packaging/rambo.svg "$APPDIR/usr/share/icons/hicolor/scalable/apps/rambo.svg"
cp packaging/rambo.png "$APPDIR/rambo.png"
cp packaging/rambo.png "$APPDIR/.DirIcon"

# 3. Bundled tools + python
if [ "$SKIP_TOOLS" -eq 0 ]; then
  echo "== Fetching 12 bundled tools"
  python3 packaging/pack_tools.py packaging/tools.lock.json "$ARCH" "$APPDIR" "${FALLBACK[@]}"
fi

# 4. appimagetool + static type2-runtime (works with FUSE3 or FUSE2)
APPIMAGETOOL="${APPIMAGETOOL:-}"
RUNTIME_FILE="${RUNTIME_FILE:-}"
if [ -z "$APPIMAGETOOL" ]; then
  mkdir -p "$CACHE/bin"
  if [ "$ARCH" = "x86_64" ]; then
    AT_URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
    AT_NAME="appimagetool-x86_64.AppImage"
  else
    AT_URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-aarch64.AppImage"
    AT_NAME="appimagetool-aarch64.AppImage"
  fi
  if [ ! -s "$CACHE/bin/$AT_NAME" ]; then
    curl -fL --retry 2 -o "$CACHE/bin/$AT_NAME" "$AT_URL" || true
  fi
  APPIMAGETOOL="$CACHE/bin/$AT_NAME"
fi
if [ -z "$RUNTIME_FILE" ]; then
  mkdir -p "$CACHE/bin"
  RT_URL="https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-$ARCH"
  RT_NAME="runtime-$ARCH"
  if [ ! -s "$CACHE/bin/$RT_NAME" ]; then
    curl -fL --retry 2 -o "$CACHE/bin/$RT_NAME" "$RT_URL" || true
  fi
  RUNTIME_FILE="$CACHE/bin/$RT_NAME"
fi

OUT="$DIST/Rambo-${VERSION}-${ARCH}.AppImage"
UPDATE_INFO="gh-releases-zsync|besoeasy|rambo|latest|Rambo-*-${ARCH}.AppImage.zsync"
rm -f "$OUT" "$OUT.zsync"
if [ -s "$APPIMAGETOOL" ] && head -c 20 "$APPIMAGETOOL" | grep -q "ELF\|#!"; then
  chmod +x "$APPIMAGETOOL"
  RUNTIME_ARGS=()
  if [ -s "$RUNTIME_FILE" ]; then
    chmod +x "$RUNTIME_FILE"
    RUNTIME_ARGS=(--runtime-file "$RUNTIME_FILE")
  else
    echo "[warn] type2-runtime unavailable; appimagetool may use its default runtime"
  fi
  echo "== Packing $OUT"
  if [ "$ARCH" = "x86_64" ]; then
    if [ ${#RUNTIME_ARGS[@]} -gt 0 ]; then
      ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream "${RUNTIME_ARGS[@]}" -u "$UPDATE_INFO" "$APPDIR" "$OUT"
    else
      ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream -u "$UPDATE_INFO" "$APPDIR" "$OUT"
    fi
  else
    echo "arm64: run appimagetool for aarch64 on an arm64 host or qemu; copying AppDir"
    tar -C "$DIST" -czf "$DIST/Rambo-${VERSION}-${ARCH}-AppDir.tar.gz" "AppDir-$ARCH"
  fi
else
  echo "[warn] appimagetool unavailable: AppDir staged at $APPDIR"
  echo "$APPIMAGETOOL" > "$DIST/APPIMAGETOOL_MISSING"
fi
( cd "$DIST" && find . -maxdepth 1 -type f \( -name "Rambo-*.AppImage" -o -name "Rambo-*.AppImage.zsync" \) -print0 | xargs -0 -r sha256sum > SHA256SUMS )
echo "== Done: $OUT"
