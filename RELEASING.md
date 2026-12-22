# Releasing AuraScribe

Our own tools and concepts are named with the `aun-` prefix; internal names never ship.

## Steps

1. Update the workspace version in `Cargo.toml`, `package.json`, plugin manifests in `plugins/`, and `CHANGELOG.md`.
2. Run `cargo test --workspace` and verify `README.md`, `llms.txt`, and plugin schemas match the CLI.
3. Merge to `main` and wait for CI (`CI` workflow) to pass.
4. Push an annotated version tag (`git tag -a vX.Y.Z -m "AuraScribe vX.Y.Z" && git push origin vX.Y.Z`).
5. Verify the `Release` workflow publishes all four tarballs (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`) to GitHub Releases.

6. Verify `npm view aurascribe version` prints `X.Y.Z` after the `npm-publish` OIDC job completes.
