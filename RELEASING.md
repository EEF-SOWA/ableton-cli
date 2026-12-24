# Releasing

Releases are automated: merging a version bump to `main` triggers the `Release` workflow
(`.github/workflows/release.yml`), which creates the git tag and the GitHub Release with the Rust
binaries attached. No manual tagging is required.

There is a single version for the whole repository: the CLI version (`version` in
`rust/app/Cargo.toml`) and the Remote Script version (`REMOTE_SCRIPT_VERSION`) must always be equal.
Unit tests and the release workflow enforce this.

## Steps

1. In a PR, bump the version in both places to the same `X.Y.Z`:
   - `rust/app/Cargo.toml` — `version`
   - `remote_script/AbletonCliRemote/command_backend_contract.py` — `REMOTE_SCRIPT_VERSION`
2. Refresh version strings in doc examples if they reference the old version:
   - `skills/ableton-cli/SKILL.md` (ping example payload)
   - `docs/skills/examples/ping.json`
3. Refresh `Cargo.lock` and run the checks (see [CONTRIBUTING.md](CONTRIBUTING.md#development)):

   ```bash
   cargo test --workspace
   uv run pytest
   ```

   Recorded cases in `rust/app-cases/` that print the version need the new version too.

4. Merge the PR into `main`.

## What the workflow does

On every push to `main`:

1. `check` reads the version from `rust/app/Cargo.toml`, fails if it differs from
   `REMOTE_SCRIPT_VERSION`, and looks for an existing `vX.Y.Z` tag. If the tag exists (no version
   bump), the workflow stops, so normal merges are a no-op.
2. `test-remote-script` runs the Remote Script lint, format, Python 3.11 and pytest checks.
3. `build`, on macOS and Linux:
   - runs `cargo fmt`, `clippy` and `cargo test`
   - builds `ableton-cli` and `ableton-cli-mcp` and packages them as
     `ableton-cli-vX.Y.Z-<target>.tar.gz`
   - smoke-tests the unpacked archive outside the checkout: `--version`,
     `install-remote-script --yes`, `install-skill --target claude --dry-run --yes`
4. `release` (only when everything passed) writes `SHA256SUMS.txt` for the archives, then creates the
   tag and the GitHub Release with both archives and the checksums (`gh release create`).

The archives are `aarch64-apple-darwin` and `x86_64-unknown-linux-gnu`. Intel macOS and Windows have
none; users build from source with `cargo install --path rust/app`.

## Verifying a release

Download the archive for your platform and `SHA256SUMS.txt` from the GitHub Release, then:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS.txt
tar -xzf ableton-cli-vX.Y.Z-<target>.tar.gz
./ableton-cli --version
```

The macOS binaries are not signed or notarized. After a browser download, remove the quarantine
attribute before running them:

```bash
xattr -d com.apple.quarantine ableton-cli ableton-cli-mcp
```
