#!/usr/bin/env bash
set -euo pipefail

REPO="aunysillyme-dev/aurascribe"
INSTALL_DIR="${AURASCRIBE_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${AURASCRIBE_VERSION:-latest}"
BASE="https://github.com/$REPO/releases"
if [[ "$VERSION" == latest ]]; then
  BASE="$BASE/latest/download"
elif [[ "$VERSION" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  BASE="$BASE/download/v${VERSION#v}"
else
  echo "Expected AURASCRIBE_VERSION=latest or a release like v0.1.7" >&2
  exit 1
fi

platform="$(uname -s)-$(uname -m)"
case "$platform" in
  Darwin-arm64)  target="aarch64-apple-darwin" ;;
  Darwin-x86_64) target="x86_64-apple-darwin" ;;
  Linux-x86_64)  target="x86_64-unknown-linux-gnu" ;;
  Linux-aarch64) target="aarch64-unknown-linux-gnu" ;;
  *) target="" ;;
esac
if [[ "$platform" == Linux-* ]] && ! getconf GNU_LIBC_VERSION >/dev/null 2>&1; then
  echo "Linux binaries require glibc. Build from source on musl." >&2
  target=""
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$INSTALL_DIR"
file="aurascribe-$target.tar.gz"
if [[ -n "$target" ]] && curl -fsSL --retry 2 "$BASE/$file" -o "$tmp/$file"; then
  curl -fsSL --retry 2 "$BASE/$file.sha256" -o "$tmp/$file.sha256"
  if command -v sha256sum >/dev/null 2>&1; then
    sum=$(sha256sum "$tmp/$file")
  else
    sum=$(shasum -a 256 "$tmp/$file")
  fi
  read -r expected _ < "$tmp/$file.sha256"
  [[ "${sum%% *}" == "$expected" ]] || { echo "Invalid checksum for $file" >&2; exit 1; }
  tar -xzf "$tmp/$file" -C "$tmp" aurascribe
  "$tmp/aurascribe" --version || { echo "Build from source with cargo install --locked --git https://github.com/$REPO aurascribe-cli" >&2; exit 1; }
  install -m 755 "$tmp/aurascribe" "$INSTALL_DIR/aurascribe"
else
  echo "No prebuilt download for $platform ($VERSION). Source builds require Rust 1.89 or newer." >&2
  args=(install --locked --root "$tmp/build" --git "https://github.com/$REPO")
  if [[ "$VERSION" != latest ]]; then args+=(--tag "v${VERSION#v}"); fi
  command -v cargo >/dev/null || { echo "Install Cargo or visit https://github.com/$REPO/releases" >&2; exit 1; }
  cargo "${args[@]}" aurascribe-cli
  install -m 755 "$tmp/build/bin/aurascribe" "$INSTALL_DIR/aurascribe"
fi
echo "Installed aurascribe to $INSTALL_DIR/aurascribe"
case ":${PATH:-}:" in
  *":$INSTALL_DIR:"*) ;;
  *) printf 'Add this to your shell profile and run it now: export PATH=%q:"$PATH"\n' "$INSTALL_DIR" ;;
esac
