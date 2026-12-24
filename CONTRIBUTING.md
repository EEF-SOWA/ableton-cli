# Contributing to ableton-cli

This document covers developer workflows for local validation, quality gates, and pre-merge checks.

## Development

The CLI and MCP server are Rust (`rust/app`, with `rust/audio-analysis-rs`). Python is used only for
the Live Remote Script (`remote_script/`), its tests (`tests/`) and `tools/`; it targets the Python 3.11
interpreter inside Live 12, so Remote Script code must run on 3.11 and use only the standard library.

Rust, from the repository root (a Cargo workspace; build output goes to `rust/app/target`):

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --bins
```

Remote Script, with [uv](https://docs.astral.sh/uv/):

```bash
uv sync --dev
uv run ruff check remote_script tests tools
uv run ruff format --check remote_script tests tools
uv run python tools/check_remote_script_runtime.py
uv run pytest
```

`rust/app/build.rs` embeds `remote_script/AbletonCliRemote/` and `skills/ableton-cli/SKILL.md` in the
binary. Rebuild the CLI after changing either one, then run `ableton-cli install-remote-script --yes`.

## Public Contract Boundary

The following are treated as public/stable contracts:

- README and `docs/reference.md` command surface (`song`, `transport`, `track`, `tracks`, `clip`, `arrangement`, `browser`, `device`, `synth`, `effect`, `batch`, `setup`)
- JSON output envelope shape (`ok`, `command`, `args`, `result`, `error`)
- fixed CLI exit codes and documented error codes
- TCP JSONL protocol request/response envelope and protocol versioning rules
- `rust/app/assets/command_surface_snapshot.json`: every command, option and help text. `--help`, usage errors and the MCP tool schemas are generated from it, so edit it by hand together with the command it describes.
- the remote command set and its hash (`tests/test_command_set_hash_stability.py`)

`rust/app-cases/` holds 809 recorded invocations with their expected output. `cargo test` replays them. When you change a contract on purpose, update the affected cases in the same commit and say why.

Internal modules can be refactored freely as long as public contracts and tests stay green.

## Single-Source Argument Shape Pattern

When an argument shape (for example MIDI note fields) is validated on both the CLI and the Remote Script, define it once per side as a data table of field specs rather than hand-writing per-field checks. The CLI is Rust and the Remote Script is Python, so each side keeps its own copy (see `rust/app/src/notes.rs` and `remote_script/AbletonCliRemote/note_fields.py`). Drift tests assert that the copies stay identical: `tests/test_rust_parity.py` for note fields and the idempotency key bound, `tests/test_command_registry_remote_parity.py` and the unit tests in `rust/app/src/command_registry.rs` for the command set.

## Commit Hook

Enable repository-managed git hooks to check formatting and lint on every commit:

```bash
./scripts/install_git_hooks.sh
```

This installs `.githooks/pre-commit`, which runs:

- `uv run ruff check remote_script tests tools`
- `uv run ruff format --check remote_script tests tools`
- `cargo fmt --all --check`

## Merge Gate

Before merge, wait until all required checks are green on the PR head commit:

```bash
gh pr checks --watch
```

`main` should require these status checks (set them in the repository's branch protection settings):

- `rust (macos-latest)`
- `rust (ubuntu-latest)`
- `remote-script`

Do not merge while any required check is pending or failing.

## GitHub Actions Pinning

Every `uses:` in `.github/workflows/` is pinned to a full commit SHA with a version comment,
managed by [pinact](https://github.com/suzuki-shunsuke/pinact) (configuration: `.pinact.yaml`).
The `pinact` CI job fails when an action is unpinned or its version comment does not match the SHA.

After adding or changing an action, pin it:

```bash
pinact run
```

To move every action to its latest release (releases younger than the `min_age` in `.pinact.yaml` are held back):

```bash
pinact run --update
```

Dependabot (`.github/dependabot.yml`) also opens a weekly grouped PR that updates the pinned SHAs.
