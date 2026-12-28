#!/usr/bin/env bash
# Build the latest Rambo AppImage from the current tree.
#
# Usage:
#   ./build.sh                  Build the AppImage for this machine's arch
#   ./build.sh --arch aarch64   Build/stage for aarch64 (needs arm64 host,
#                               qemu, or CARGO_TARGET_*_LINKER — see
#                               packaging/build-appimage.sh)
#   ./build.sh --pull           git pull --ff-only first (clean tree required)
#   ./build.sh --skip-tools     Faster dev image without the bundled tools
#   ./build.sh --fallback-host  Tool fallback for pack_tools.py (see packaging/)
#
# Env: ARCH=x86_64|aarch64 (overridden by --arch), CARGO_BUILD_TARGET,
#      APPIMAGETOOL. Output: dist/Rambo-<version>-<arch>.AppImage (+ SHA256SUMS)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

PULL=0
ARCH_ARG=""
PASSTHRU=()
while [ $# -gt 0 ]; do
  case "$1" in
    --pull) PULL=1; shift ;;
    -h|--help)
      sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
      exit 0 ;;
    --arch) ARCH_ARG="$2"; PASSTHRU+=(--arch "$2"); shift 2 ;;
    --arch=*) ARCH_ARG="${1#*=}"; PASSTHRU+=("$1"); shift ;;
    --skip-tools|--fallback-host) PASSTHRU+=("$1"); shift ;;
    *) echo "build.sh: unknown argument $1 (try --help)" >&2; exit 2 ;;
  esac
done

# --- Optional: update to the latest committed code first -------------------
if [ "$PULL" = "1" ]; then
  echo "== git pull --ff-only"
  git pull --ff-only
fi

# --- Toolchain preflight -----------------------------------------------------
sys_libs_hint() {
  [ -r /etc/os-release ] && . /etc/os-release 2>/dev/null || true
  case "${ID:-} ${ID_LIKE:-}" in
    *debian*|*ubuntu*|*linuxmint*)
      echo "sudo apt-get install -y build-essential pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libfontconfig-dev libfreetype-dev" ;;
    *fedora*|*rhel*|*centos*|*rocky*|*alma*)
      echo "sudo dnf install -y gcc pkgconf-pkg-config libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel fontconfig-devel freetype-devel" ;;
    *arch*|*manjaro*)
      echo "sudo pacman -S base-devel pkgconf libxkbcommon wayland libx11 fontconfig freetype2" ;;
    *opensuse*|*sles*)
      echo "sudo zypper install -y gcc pkg-config libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel fontconfig-devel freetype-devel" ;;
    *)
      echo "install gcc + pkg-config and the xkbcommon/xkbcommon-x11/wayland/X11/fontconfig/freetype -dev (or -devel) system packages" ;;
  esac
}
export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found in PATH — install Rust 1.85+ first: https://rustup.rs" >&2
  exit 1
fi
for tool in python3 curl; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "error: $tool not found in PATH (needed to fetch bundled tools/appimagetool)" >&2
    echo "  install tools + system libs with: $(sys_libs_hint)" >&2
    exit 1
  }
done
if ! command -v cc >/dev/null 2>&1; then
  echo "error: no C linker (cc) in PATH — release binary cannot link" >&2
  echo "  install compiler + system libs with: $(sys_libs_hint)" >&2
  exit 1
fi
# GPUI links -lxkbcommon/-lxkbcommon-x11: the -dev symlinks/.pc files must
# exist. Runtime libs alone fail at link time ("unable to find library
# -lxkbcommon") — catch that here, before the long release compile.
missing=""
if ! command -v pkg-config >/dev/null 2>&1; then
  missing=" pkg-config"
else
  pkg-config --exists xkbcommon || missing="$missing xkbcommon"
  pkg-config --exists xkbcommon-x11 || missing="$missing xkbcommon-x11"
fi
if [ -n "$missing" ]; then
  echo "error: missing system libraries:$missing — GPUI binary cannot link (-lxkbcommon)" >&2
  echo "  install compiler + system libs with: $(sys_libs_hint)" >&2
  exit 1
fi

# --- Architecture: explicit --arch / $ARCH, else this machine ----------------
if [ -z "$ARCH_ARG" ]; then
  case "${ARCH:-$(uname -m)}" in
    x86_64|amd64) ARCH_ARG=x86_64 ;;
    aarch64|arm64) ARCH_ARG=aarch64 ;;
    *) echo "build.sh: unsupported machine arch $(uname -m) (pass --arch)" >&2; exit 2 ;;
  esac
  PASSTHRU+=(--arch "$ARCH_ARG")
fi

echo "== Building Rambo AppImage ($ARCH_ARG) from $(git rev-parse --short HEAD 2>/dev/null || echo unknown commit)"
bash packaging/build-appimage.sh "${PASSTHRU[@]}"
echo "== Built:"
ls -lh "$ROOT"/dist/Rambo-*-"$ARCH_ARG".AppImage 2>/dev/null \
  || echo "   (no AppImage packed — see packaging output above; AppDir is staged under dist/)"
