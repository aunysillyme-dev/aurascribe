#!/usr/bin/env bash
set -euo pipefail

REPO="aunysillyme-dev/aurascribe"
RELEASES_URL="https://github.com/$REPO/releases"
INSTALL_DIR="${AURASCRIBE_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$INSTALL_DIR"

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"
case "$OS-$ARCH" in
  darwin-arm64)  TARGET="aarch64-apple-darwin" ;;
  darwin-x86_64) TARGET="x86_64-apple-darwin" ;;
  linux-x86_64)  TARGET="x86_64-unknown-linux-gnu" ;;
  linux-aarch64) TARGET="aarch64-unknown-linux-gnu" ;;
  *) echo "Unsupported platform: $OS-$ARCH (install from source with cargo install --git https://github.com/$REPO aurascribe-cli)"; exit 1 ;;
esac

URL="https://github.com/$REPO/releases/latest/download/aurascribe-${TARGET}.tar.gz"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

on_path() {
  case ":$PATH:" in
    *":$INSTALL_DIR:"*) return 0 ;;
    *) return 1 ;;
  esac
}

print_path_hint() {
  if ! on_path; then
    echo "Add $INSTALL_DIR to your PATH with: export PATH=\"$INSTALL_DIR:\$PATH\""
  fi
}

curl_exit=0
curl -fsSL "$URL" -o "$TMP/aurascribe.tar.gz" || curl_exit=$?
if [ "$curl_exit" -eq 0 ]; then
  tar -xzf "$TMP/aurascribe.tar.gz" -C "$TMP"
  install -m 755 "$TMP/aurascribe" "$INSTALL_DIR/aurascribe"
  echo "Installed aurascribe to $INSTALL_DIR/aurascribe"
  print_path_hint
else
  echo "Download failed: $URL (curl exit status $curl_exit)"
  if command -v cargo >/dev/null 2>&1; then
    echo "Prebuilt release tarball not found yet; building from source with cargo..."
    cargo install --git "https://github.com/$REPO" aurascribe-cli
    print_path_hint
  else
    echo "cargo is not on PATH; see $RELEASES_URL or run: cargo install --git https://github.com/$REPO aurascribe-cli"
    exit 1
  fi
fi
