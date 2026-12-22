#!/usr/bin/env node
"use strict";

const { spawnSync } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");
const pkg = require("../package.json");

const REPO = "aunysillyme-dev/aurascribe";

function resolveTarget() {
  const key = `${process.platform}-${process.arch}`;
  const map = {
    "darwin-arm64": "aarch64-apple-darwin",
    "darwin-x64": "x86_64-apple-darwin",
    "linux-x64": "x86_64-unknown-linux-gnu",
    "linux-arm64": "aarch64-unknown-linux-gnu",
  };
  const target = map[key];
  if (!target) {
    process.stderr.write(
      `Unsupported platform ${key}. Install from source with: cargo install --git https://github.com/${REPO} aurascribe-cli\n`
    );
    process.exit(1);
  }
  return target;
}

function getCacheDir(version) {
  const base =
    process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache");
  return path.join(base, "aurascribe", `v${version}`);
}

async function downloadBinary(version, binPath) {
  const target = resolveTarget();
  const url = `https://github.com/${REPO}/releases/download/v${version}/aurascribe-${target}.tar.gz`;
  const dir = path.dirname(binPath);
  fs.mkdirSync(dir, { recursive: true });

  const tgzPath = path.join(dir, `aurascribe-${target}.${process.pid}.tar.gz`);
  process.stderr.write(`Downloading aurascribe v${version} (${target})...\n`);

  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) {
    throw new Error(`Failed to download ${url}: HTTP ${res.status}`);
  }
  const buf = Buffer.from(await res.arrayBuffer());
  fs.writeFileSync(tgzPath, buf);

  const untar = spawnSync("tar", ["-xzf", tgzPath, "-C", dir], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  try {
    fs.unlinkSync(tgzPath);
  } catch (_) {}

  if (untar.status !== 0) {
    throw new Error(
      `Failed to extract aurascribe tarball: ${untar.stderr?.toString() || ""}`
    );
  }
  fs.chmodSync(binPath, 0o755);
}

async function main() {
  let binPath = process.env.AURASCRIBE_BIN;
  if (!binPath) {
    binPath = path.join(getCacheDir(pkg.version), "aurascribe");
    if (!fs.existsSync(binPath)) {
      await downloadBinary(pkg.version, binPath);
    }
  }

  const result = spawnSync(binPath, process.argv.slice(2), {
    stdio: "inherit",
  });
  if (result.error) {
    process.stderr.write(`Failed to launch aurascribe: ${result.error.message}\n`);
    process.exit(1);
  }
  process.exit(result.status ?? 1);
}

main().catch((err) => {
  process.stderr.write(`aurascribe launcher error: ${err.message}\n`);
  process.exit(1);
});
