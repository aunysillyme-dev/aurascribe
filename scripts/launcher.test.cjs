const { test } = require("node:test");
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { downloadBinary } = require("../bin/aurascribe.js");

test("only verified tarballs replace the cached binary, including concurrent first installs", async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "aurascribe-install-"));
  const original = global.fetch;
  t.after(() => {
    global.fetch = original;
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const target = path.join(dir, "aurascribe");
  fs.writeFileSync(target, "new");
  const tar = execFileSync("tar", ["-czf", "-", "-C", dir, "aurascribe"]);
  fs.writeFileSync(target, "old");
  let checksum = "bad";
  global.fetch = async (url) => new Response(url.endsWith(".sha256") ? checksum : tar);
  await assert.rejects(downloadBinary("0.0.1", target), /Checksum mismatch/);
  assert.equal(fs.readFileSync(target, "utf8"), "old");
  checksum = createHash("sha256").update(tar).digest("hex") + "  archive.tar.gz\n";
  fs.unlinkSync(target);
  await Promise.all([downloadBinary("0.0.1", target), downloadBinary("0.0.1", target)]);
  assert.equal(fs.readFileSync(target, "utf8"), "new");
  assert.deepEqual(fs.readdirSync(dir), ["aurascribe"]);
  fs.accessSync(target, fs.constants.X_OK);
});
