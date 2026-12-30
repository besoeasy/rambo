#!/bin/sh
# Rambo installer and updater for Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh
#
# Run again any time to update to the latest release. Installs a static Linux
# binary into ~/.local/bin (or /usr/local/bin when run as root).
#
# Options:
#   --version <X.YYMM.Z>   Install a specific release
#   --dir <path>           Install directory
#   --force                Reinstall even if already up to date
#   --no-modify-path       Do not add ~/.local/bin to shell config
#   --help, -h             Show this help
#
# Environment:
#   RAMBO_VERSION          Same as --version
#   RAMBO_INSTALL_DIR      Same as --dir
#   GITHUB_TOKEN           Optional GitHub token (avoids API rate limits)
#   NO_COLOR=1             Disable colored output

set -eu

REPO="besoeasy/rambo"
API_BASE="${GITHUB_API_URL:-https://api.github.com}"
API_BASE="${API_BASE%/}"
DOWNLOAD_BASE="${RAMBO_DOWNLOAD_BASE:-https://github.com/${REPO}/releases/download}"
DOWNLOAD_BASE="${DOWNLOAD_BASE%/}"

VERSION="${RAMBO_VERSION:-}"
INSTALL_DIR="${RAMBO_INSTALL_DIR:-}"
FORCE=0
MODIFY_PATH=1

TMP_DIR=""
TMP_BIN=""
cleanup() {
  [ -n "${TMP_BIN:-}" ] && rm -f "$TMP_BIN" 2>/dev/null || true
  [ -n "${TMP_DIR:-}" ] && rm -rf "$TMP_DIR" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

have() { command -v "$1" >/dev/null 2>&1; }

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-}" != "dumb" ]; then
  BOLD="$(printf '\033[1m')"
  DIM="$(printf '\033[2m')"
  RED="$(printf '\033[31m')"
  GREEN="$(printf '\033[32m')"
  YELLOW="$(printf '\033[33m')"
  CYAN="$(printf '\033[36m')"
  NC="$(printf '\033[0m')"
else
  BOLD=""; DIM=""; RED=""; GREEN=""; YELLOW=""; CYAN=""; NC=""
fi

log()  { printf '%s▸%s %s\n' "$CYAN" "$NC" "$*"; }
ok()   { printf '%s✔%s %s\n' "$GREEN" "$NC" "$*"; }
warn() { printf '%s⚠%s %s\n' "$YELLOW" "$NC" "$*" >&2; }
die()  { printf '%s✖%s %s\n' "$RED" "$NC" "$*" >&2; exit 1; }

usage() {
  cat <<HELP
${BOLD}Rambo installer and updater${NC}

Usage:
  curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh
  curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh -s -- --version 0.2612.42461

Options:
  --version <X.YYMM.Z>   install a specific release (default: latest)
  --dir <path>           install directory (default: ~/.local/bin, or /usr/local/bin as root)
  --force                reinstall even if already up to date
  --no-modify-path       do not add ~/.local/bin to shell config
  -h, --help             show this help

Environment:
  RAMBO_VERSION          same as --version
  RAMBO_INSTALL_DIR      same as --dir
  GITHUB_TOKEN           optional GitHub token for API rate limits
  NO_COLOR=1             disable colored output
HELP
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      [ $# -ge 2 ] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    --version=*) VERSION="${1#*=}"; shift ;;
    --dir)
      [ $# -ge 2 ] || die "--dir requires a path"
      INSTALL_DIR="$2"
      shift 2
      ;;
    --dir=*) INSTALL_DIR="${1#*=}"; shift ;;
    --force) FORCE=1; shift ;;
    --no-modify-path) MODIFY_PATH=0; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "Unknown option: $1 (try --help)" ;;
  esac
done

valid_version() {
  printf '%s' "$1" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'
}

[ "$(uname -s)" = "Linux" ] || die "Rambo supports Linux only (detected $(uname -s))."

RAW_ARCH="$(uname -m)"
case "$RAW_ARCH" in
  x86_64|amd64) ARCH="x86_64" ;;
  aarch64|arm64) ARCH="aarch64" ;;
  *) die "Unsupported architecture: $RAW_ARCH (supported: x86_64, aarch64)." ;;
esac

if have curl; then
  DOWNLOADER="curl"
elif have wget; then
  DOWNLOADER="wget"
else
  die "curl or wget is required to download Rambo."
fi

have tar || die "tar is required to unpack Rambo."
have gzip || die "gzip is required to unpack Rambo."

if [ -z "$INSTALL_DIR" ]; then
  if [ "$(id -u)" -eq 0 ]; then
    INSTALL_DIR="/usr/local/bin"
  else
    [ -n "${HOME:-}" ] || die "HOME is not set; pass --dir PATH or set RAMBO_INSTALL_DIR."
    INSTALL_DIR="$HOME/.local/bin"
  fi
fi
INSTALL_DIR="${INSTALL_DIR%/}"
[ -n "$INSTALL_DIR" ] || die "Invalid install directory: /"
BIN_PATH="$INSTALL_DIR/rambo"

fetch_stdout() {
  url="$1"
  if [ "$DOWNLOADER" = "curl" ]; then
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      curl -fsSL --connect-timeout 15 --retry 3 \
        -H "Accept: application/vnd.github+json" \
        -H "Authorization: Bearer ${GITHUB_TOKEN}" "$url"
    else
      curl -fsSL --connect-timeout 15 --retry 3 \
        -H "Accept: application/vnd.github+json" "$url"
    fi
  else
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      wget -qO- --header="Accept: application/vnd.github+json" \
        --header="Authorization: Bearer ${GITHUB_TOKEN}" "$url"
    else
      wget -qO- --header="Accept: application/vnd.github+json" "$url"
    fi
  fi
}

download_file() {
  url="$1"
  out="$2"
  if [ "$DOWNLOADER" = "curl" ]; then
    curl -fsSL --connect-timeout 15 --retry 3 -o "$out" "$url"
  else
    wget -q -O "$out" "$url"
  fi
}

path_contains() {
  case ":${PATH:-}:" in
    *":$1:"*) return 0 ;;
    *) return 1 ;;
  esac
}

configure_path() {
  if path_contains "$INSTALL_DIR"; then
    return 0
  fi

  if [ "$MODIFY_PATH" -eq 1 ] && [ -n "${HOME:-}" ] && [ "$INSTALL_DIR" = "$HOME/.local/bin" ]; then
    shell_name="${SHELL:-}"
    shell_name="${shell_name##*/}"
    case "$shell_name" in
      fish) rc="${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish"; kind="fish" ;;
      zsh)  rc="$HOME/.zshrc"; kind="posix" ;;
      bash) rc="$HOME/.bashrc"; kind="posix" ;;
      *)    rc="$HOME/.profile"; kind="posix" ;;
    esac
    mkdir -p "$(dirname "$rc")" 2>/dev/null || true
    [ -f "$rc" ] || : > "$rc" 2>/dev/null || true
    if grep -Fq "# >>> rambo installer >>>" "$rc" 2>/dev/null; then
      :
    elif [ -w "$rc" ]; then
      if [ "$kind" = "fish" ]; then
        printf '\n# >>> rambo installer >>>\nfish_add_path "$HOME/.local/bin"\n# <<< rambo installer <<<\n' >> "$rc"
      else
        printf '\n# >>> rambo installer >>>\ncase ":$PATH:" in\n  *":$HOME/.local/bin:"*) ;;\n  *) export PATH="$HOME/.local/bin:$PATH" ;;\nesac\n# <<< rambo installer <<<\n' >> "$rc"
      fi
      ok "Added $HOME/.local/bin to PATH in $rc"
    else
      warn "Could not update $rc; add $INSTALL_DIR to PATH manually."
    fi
    if [ "$shell_name" = "fish" ]; then
      printf 'Restart your shell (or run: exec fish) to use rambo.\n'
    else
      printf 'Restart your shell or run:\n  . "%s"\n' "$rc"
    fi
    printf 'For this shell only: export PATH="%s:$PATH"\n' "$INSTALL_DIR"
  else
    printf '\nAdd Rambo to your PATH:\n  export PATH="%s:$PATH"\n' "$INSTALL_DIR"
  fi
}

if [ -n "$VERSION" ]; then
  valid_version "$VERSION" || die "Invalid version '$VERSION' (expected X.YYMM.Z, for example 0.2612.42461)."
  log "Using requested version: $VERSION"
else
  log "Finding latest Rambo release..."
  release_json="$(fetch_stdout "${API_BASE}/repos/${REPO}/releases/latest")" \
    || die "Could not fetch the latest release from GitHub."
  VERSION="$(printf '%s\n' "$release_json" \
    | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' \
    | head -n 1)"
  valid_version "$VERSION" \
    || die "Could not determine the latest release version from GitHub."
fi

CURRENT=""
if [ -x "$BIN_PATH" ]; then
  CURRENT="$("$BIN_PATH" --version 2>/dev/null | awk 'NR == 1 {print $2}' || true)"
fi
if [ "$CURRENT" = "$VERSION" ] && [ "$FORCE" -eq 0 ]; then
  ok "Rambo $VERSION is already installed at $BIN_PATH"
  configure_path
  exit 0
fi

if have mktemp; then
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rambo-install.XXXXXX")"
else
  TMP_DIR="${TMPDIR:-/tmp}/rambo-install.$$"
  mkdir -p "$TMP_DIR"
fi

ASSET="rambo-${VERSION}-linux-${ARCH}.tar.gz"
ASSET_URL="${DOWNLOAD_BASE}/${VERSION}/${ASSET}"
SUMS_URL="${DOWNLOAD_BASE}/${VERSION}/SHA256SUMS"

log "Downloading $ASSET..."
download_file "$ASSET_URL" "$TMP_DIR/$ASSET" || die "Failed to download $ASSET_URL"
download_file "$SUMS_URL" "$TMP_DIR/SHA256SUMS" || die "Failed to download $SUMS_URL"

expected="$(awk -v file="$ASSET" '$2 == file || $2 == "./" file { print $1; exit }' "$TMP_DIR/SHA256SUMS" | tr '[:upper:]' '[:lower:]')"
[ -n "$expected" ] || die "No checksum entry for $ASSET in SHA256SUMS."
if have sha256sum; then
  actual="$(sha256sum "$TMP_DIR/$ASSET" | awk '{print $1}')"
elif have shasum; then
  actual="$(shasum -a 256 "$TMP_DIR/$ASSET" | awk '{print $1}')"
elif have openssl; then
  actual="$(openssl dgst -sha256 "$TMP_DIR/$ASSET" | awk '{print $NF}')"
else
  die "No SHA-256 tool found (need sha256sum, shasum, or openssl)."
fi
actual="$(printf '%s' "$actual" | tr '[:upper:]' '[:lower:]')"
[ "$actual" = "$expected" ] || die "Checksum mismatch for $ASSET (expected $expected, got $actual)."
ok "Checksum verified"

tar -xzf "$TMP_DIR/$ASSET" -C "$TMP_DIR" || die "Failed to extract $ASSET."
SRC_BIN="$TMP_DIR/rambo-${VERSION}-linux-${ARCH}/rambo"
if [ ! -f "$SRC_BIN" ]; then
  SRC_BIN="$(find "$TMP_DIR" -type f -name rambo -print | head -n 1)"
fi
[ -n "$SRC_BIN" ] && [ -f "$SRC_BIN" ] || die "Archive did not contain a rambo binary."
chmod 0755 "$SRC_BIN"
ACTUAL="$("$SRC_BIN" --version 2>/dev/null | head -n 1 || true)"
if [ "$ACTUAL" != "rambo ${VERSION}" ]; then
  die "Downloaded binary failed to run or reported '$ACTUAL' (expected 'rambo ${VERSION}')."
fi

mkdir -p "$INSTALL_DIR" || die "Could not create install directory: $INSTALL_DIR"
[ -w "$INSTALL_DIR" ] || die "No write permission for $INSTALL_DIR; use sudo or choose another --dir."
TMP_BIN="$INSTALL_DIR/.rambo.tmp.$$"
cp "$SRC_BIN" "$TMP_BIN" || die "Could not copy binary to $INSTALL_DIR"
chmod 0755 "$TMP_BIN"
mv -f "$TMP_BIN" "$BIN_PATH" || die "Could not install binary to $BIN_PATH"
TMP_BIN=""

INSTALLED="$("$BIN_PATH" --version 2>/dev/null || true)"
[ "$INSTALLED" = "rambo ${VERSION}" ] || die "Installed binary failed verification: $INSTALLED"

if [ -n "$CURRENT" ] && [ "$CURRENT" != "$VERSION" ]; then
  ok "Updated Rambo $CURRENT → $VERSION at $BIN_PATH"
elif [ -n "$CURRENT" ]; then
  ok "Reinstalled Rambo $VERSION at $BIN_PATH"
else
  ok "Installed Rambo $VERSION at $BIN_PATH"
fi
configure_path
