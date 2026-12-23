#!/usr/bin/env node
"use strict";

const { spawnSync } = require("child_process");
const fs = require("fs");
const { createHash } = require("node:crypto");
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
  if (!target || (process.platform === "linux" && !process.report.getReport().header.glibcVersionRuntime)) {
    process.stderr.write(
      `No prebuilt binary for ${key} (Linux requires glibc). Install from source with: cargo install --git https://github.com/${REPO} aurascribe-cli\n`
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

  const staging = fs.mkdtempSync(path.join(dir, ".download-"));
  try {
    const archive = path.join(staging, "release.tar.gz");
    process.stderr.write(`Downloading aurascribe v${version} (${target})...\n`);
    const [response, checksum] = await Promise.all(
      [url, url + ".sha256"].map(async (asset) => {
        const res = await fetch(asset, { signal: AbortSignal.timeout(120000) });
        if (!res.ok) throw new Error(`Failed to download ${asset}: HTTP ${res.status}`);
        return res;
      })
    );
    const data = Buffer.from(await response.arrayBuffer());
    const expected = (await checksum.text()).trim().split(/\s+/)[0];
    if (createHash("sha256").update(data).digest("hex") !== expected) {
      throw new Error(`Checksum mismatch for ${url}`);
    }
    fs.writeFileSync(archive, data);
    const untar = spawnSync("tar", ["-xzf", archive, "-C", staging, "aurascribe"]);
    if (untar.error) throw untar.error;
    if (untar.status !== 0) throw new Error(`tar: ${untar.stderr}`);
    const executable = path.join(staging, "aurascribe");
    fs.chmodSync(executable, 0o755);
    fs.renameSync(executable, binPath);
  } finally {
    fs.rmSync(staging, { recursive: true, force: true });
  }
}

async function main() {
  const override = process.env.AURASCRIBE_BIN;
  const binPath = override || path.join(getCacheDir(pkg.version), "aurascribe");
  const launch = () => spawnSync(binPath, process.argv.slice(2), { stdio: "inherit" });
  if (!override && !fs.existsSync(binPath)) await downloadBinary(pkg.version, binPath);
  let result = launch();
  if (!override && ["ENOEXEC", "EACCES"].includes(result.error?.code)) {
    await downloadBinary(pkg.version, binPath);
    result = launch();
  }
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}

module.exports = { downloadBinary, getCacheDir };
if (require.main === module) main().catch((err) => {
  process.stderr.write(`aurascribe launcher error: ${err.message}\n`);
  process.exitCode = 1;
});
