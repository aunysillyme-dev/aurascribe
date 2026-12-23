#!/usr/bin/env bash
# Render a tap's Formula/aurascribe.rb from a completed stable GitHub release.
set -euo pipefail

if [[ $# != 1 || ! $1 =~ ^v?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  echo "Usage: bash scripts/homebrew-formula.sh [v]MAJOR.MINOR.PATCH" >&2
  exit 2
fi
version=${1#v}
homepage=https://github.com/aunysillyme-dev/aurascribe
releases=$homepage/releases/download

checksum_for() {
  local file="aurascribe-$1.tar.gz" line digest
  line=$(curl --proto '=https' --fail --silent --show-error --location \
    --max-time 30 --retry 2 "$releases/v$version/$file.sha256") || return 1
  digest=${line%% *}
  # Both sha256sum and shasum use two spaces before a text-mode filename.
  if [[ ! $digest =~ ^[0-9a-f]{64}$ || $line != "$digest  $file" ]]; then
    echo "Invalid checksum or filename for v$version/$file" >&2
    return 1
  fi
  printf '%s' "$digest"
}

# Fetch all four sidecars before emitting any Ruby, including on partial releases.
mac_arm=$(checksum_for aarch64-apple-darwin)
mac_intel=$(checksum_for x86_64-apple-darwin)
linux_arm=$(checksum_for aarch64-unknown-linux-gnu)
linux_intel=$(checksum_for x86_64-unknown-linux-gnu)

cat <<RUBY
class Aurascribe < Formula
  desc "Transcribe and search audio and video with Gemini"
  homepage "$homepage"
  version "$version"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      url "$releases/v#{version}/aurascribe-aarch64-apple-darwin.tar.gz"
      sha256 "$mac_arm"
    end
    on_intel do
      url "$releases/v#{version}/aurascribe-x86_64-apple-darwin.tar.gz"
      sha256 "$mac_intel"
    end
  end

  on_linux do
    on_arm do
      url "$releases/v#{version}/aurascribe-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_arm"
    end
    on_intel do
      url "$releases/v#{version}/aurascribe-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_intel"
    end
  end

  def install
    bin.install "aurascribe"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/aurascribe --version")
    request = '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
    assert_match "transcribe_media", pipe_output("#{bin}/aurascribe mcp", "#{request}\\n", 0)
  end
end
RUBY
