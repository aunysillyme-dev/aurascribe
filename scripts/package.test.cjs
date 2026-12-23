const { test } = require("node:test");
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const pkg = require("../package.json");

test("workspace and plugin versions match the launcher", () => {
  const metadata = JSON.parse(execFileSync("cargo", ["metadata", "--format-version=1", "--locked", "--no-deps"]));
  for (const crate of metadata.packages) {
    assert.equal(crate.version, pkg.version, crate.name);
  }
  assert.equal(require("../plugins/antigravity/plugin.json").version, pkg.version);
  assert.equal(require("../plugins/claude/.claude-plugin/plugin.json").version, pkg.version);
});

test("npm package includes the launcher, excludes the web app and stays under 25 kB", () => {
  const report = JSON.parse(execFileSync("npm", ["pack", "--dry-run", "--json"]));
  // npm 12 keys the report by package name; earlier releases return an array.
  const pack = report[pkg.name] ?? report[0];
  assert.equal(pack.version, pkg.version);
  assert.ok(pack.files.some(({ path }) => path === pkg.bin.aurascribe));
  assert.deepEqual(pack.files.filter(({ path }) => path.startsWith("web/")), []);
  assert.ok(pack.size < 25_000, `Packed size: ${pack.size} bytes`);
});
