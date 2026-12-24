#!/usr/bin/env node
"use strict";

const { spawnSync } = require("child_process");
const fs = require("fs");
const { createHash } = require("node:crypto");
const os = require("os");
const path = require("path");
const pkg = require("../package.json");

const REPO = "aunysillyme-dev/aurascribe";

function resolveTarget(platform = process.platform, arch = process.arch) {
  const key = `${platform}-${arch}`;
  const map = {
    "darwin-arm64": { target: "aarch64-apple-darwin", ext: "tar.gz", bin: "aurascribe" },
    "darwin-x64": { target: "x86_64-apple-darwin", ext: "tar.gz", bin: "aurascribe" },
    "linux-x64": { target: "x86_64-unknown-linux-gnu", ext: "tar.gz", bin: "aurascribe" },
    "linux-arm64": { target: "aarch64-unknown-linux-gnu", ext: "tar.gz", bin: "aurascribe" },
    "win32-x64": { target: "x86_64-pc-windows-msvc", ext: "zip", bin: "aurascribe.exe" },
    "win32-arm64": { target: "x86_64-pc-windows-msvc", ext: "zip", bin: "aurascribe.exe" },
  };
  const spec = map[key];
  if (!spec || (platform === "linux" && !process.report.getReport().header.glibcVersionRuntime)) {
    process.stderr.write(
      `No prebuilt binary for ${key} (Linux requires glibc). Install from source with: cargo install --git https://github.com/${REPO} aurascribe-cli\n`
    );
    process.exit(1);
  }
  return spec;
}

function getCacheDir(version) {
  const base =
    process.platform === "win32"
      ? process.env.LOCALAPPDATA || path.join(os.homedir(), ".cache")
      : process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache");
  return path.join(base, "aurascribe", `v${version}`);
}

async function downloadBinary(version, binPath) {
  const { target, ext, bin } = resolveTarget();
  const url = `https://github.com/${REPO}/releases/download/v${version}/aurascribe-${target}.${ext}`;
  const dir = path.dirname(binPath);
  fs.mkdirSync(dir, { recursive: true });

  const staging = fs.mkdtempSync(path.join(dir, ".download-"));
  try {
    const archive = path.join(staging, `release.${ext}`);
    process.stderr.write(`Downloading aurascribe v${version} (${target})...\n`);
    const [response, checksum] = await Promise.all(
      [url, url + ".sha256"].map(async (asset) => {
        const res = await fetch(asset, { signal: AbortSignal.timeout(120000) });
        if (!res.ok) throw new Error(`Failed to download ${asset}: HTTP ${res.status}`);
        return res;
      })
    );
    const data = Buffer.from(await response.arrayBuffer());
    const expected = (await checksum.text()).trim().split(/\s+/)[0].toLowerCase();
    if (createHash("sha256").update(data).digest("hex") !== expected) {
      throw new Error(`Checksum mismatch for ${url}`);
    }
    fs.writeFileSync(archive, data);
    if (ext === "zip") {
      const unzip = spawnSync("tar", ["-xf", archive, "-C", staging, bin]);
      if (unzip.error || unzip.status !== 0) {
        const ps = spawnSync(
          "powershell",
          [
            "-NoProfile",
            "-Command",
            `Expand-Archive -Path '${archive.replace(/'/g, "''")}' -DestinationPath '${staging.replace(/'/g, "''")}' -Force`,
          ],
          { encoding: "utf8" }
        );
        if (ps.error) throw ps.error;
        if (ps.status !== 0) throw new Error(`Expand-Archive: ${ps.stderr}`);
      }
    } else {
      const untar = spawnSync("tar", ["-xzf", archive, "-C", staging, bin]);
      if (untar.error) throw untar.error;
      if (untar.status !== 0) throw new Error(`tar: ${untar.stderr}`);
    }
    const executable = path.join(staging, bin);
    if (process.platform !== "win32") fs.chmodSync(executable, 0o755);
    fs.renameSync(executable, binPath);
  } finally {
    fs.rmSync(staging, { recursive: true, force: true });
  }
}

async function main() {
  const override = process.env.AURASCRIBE_BIN;
  const binName = process.platform === "win32" ? "aurascribe.exe" : "aurascribe";
  const binPath = override || path.join(getCacheDir(pkg.version), binName);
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

module.exports = { downloadBinary, getCacheDir, resolveTarget };
if (require.main === module) main().catch((err) => {
  process.stderr.write(`aurascribe launcher error: ${err.message}\n`);
  process.exitCode = 1;
});
