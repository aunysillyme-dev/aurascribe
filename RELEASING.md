# Releasing AuraScribe

1. Choose an unused version. Update the workspace version in `Cargo.toml`, both workspace entries in `Cargo.lock`, `package.json`, and the Claude and Antigravity manifests together. Update `CHANGELOG.md` and the Action example in `README.md`.
2. Check the locked workspace on the minimum and stable Rust toolchains. Run `cargo test --workspace --locked` and `node --test scripts/launcher.test.cjs`. Check the README examples, plugin schemas and `llms.txt` against the CLI.
3. Merge the PR with green checks. A push to main starts the Release workflow. It creates the version tag, or bumps the patch version if already taken. Use `[skip release]` in the merge subject when staging changes that belong to the next release. Let the workflow tag the commit once.
4. Verify the two macOS and two Linux tarballs (ARM64 and x86-64), their SHA-256 files and matching `aurascribe --version` output. After the latest marker moves, check the OIDC publish job, `npm view aurascribe version` and `npx --yes aurascribe@X.Y.Z --version`.
5. Generate the optional Homebrew formula with `bash scripts/homebrew-formula.sh vX.Y.Z` after the checksum files are available. Its maintainer can audit and test it in their tap.
