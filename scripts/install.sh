#!/usr/bin/env bash
set -euo pipefail

REPO="aunysillyme-dev/aurascribe"
INSTALL_DIR="${AURASCRIBE_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$INSTALL_DIR"

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"
case "$OS-$ARCH" in
  darwin-arm64)  TARGET="aarch64-apple-darwin" ;;
  darwin-x86_64) TARGET="x86_64-apple-darwin" ;;
  linux-x86_64)  TARGET="x86_64-unknown-linux-gnu" ;;
  linux-aarch64) TARGET="aarch64-unknown-linux-gnu" ;;
  *) echo "Unsupported platform: $OS-$ARCH (install from source with cargo install --git https://github.com/$REPO)"; exit 1 ;;
esac

URL="https://github.com/$REPO/releases/latest/download/aurascribe-${TARGET}.tar.gz"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if curl -fsSL "$URL" -o "$TMP/aurascribe.tar.gz" 2>/dev/null; then
  tar -xzf "$TMP/aurascribe.tar.gz" -C "$TMP"
  install -m 755 "$TMP/aurascribe" "$INSTALL_DIR/aurascribe"
  echo "Installed aurascribe to $INSTALL_DIR/aurascribe"
else
  echo "Prebuilt release tarball not found yet; building from source with cargo..."
  cargo install --git "https://github.com/$REPO" aurascribe-cli
fi
