# AGENTS.md

## Purpose

Guidance for coding agents working on `ableton-cli`. The user's direct request wins over this file. Use judgment, and keep public contracts and the user's Live Set safe.

## Project Context

`ableton-cli` is a Rust CLI and MCP server for controlling and inspecting Ableton Live through a local Python Remote Script. Humans and automation both use it. Deterministic CLI behavior, stable JSON output, fixed exit codes, and explicit failures are part of the product.

## How to Work

- Work autonomously. Ask before destructive or irreversible actions, or when the task does not authorize a public contract change.
- Follow the existing structure and naming. The smallest change that fully solves the task wins. Refactor when it clearly lowers risk or duplication.
- Add tests for behavior changes. Use red -> green -> refactor when it helps. The order is yours.
- Fail explicitly with the right error code and hint. No silent degradation.
- Avoid deprecated aliases, dual paths, and legacy adapters unless requested.

## References

Read what the task needs. The main sources are:

- `README.md` — setup, usage, security summary, exit codes.
- `docs/reference.md` — command notes, global options, protocol, batch, offline `.als` editing, plugins.
- `CONTRIBUTING.md` — workflow, contract boundary, merge gates.
- `skills/ableton-cli/SKILL.md` — command catalog.
- `docs/skills/skill-actions.md` and `docs/skills/examples/*.json` — action names, mappings, examples.
- `docs/computer-use/README.md` — GUI fallback policy and playbooks.
- `rust/HANDOFF.md` and `rust/MAP.md` — Rust app (`rust/app`) status, ADR index and port history.
- `./rust/safe-env.sh` — mandatory wrapper for `rust-anything app replay`, so recorded examples never touch running Live (`127.0.0.1:8766`) or real `$HOME`.

## Layout

- `rust/app/` — `ableton-cli` and `ableton-cli-mcp`: commands, client/runtime, output, liveset, remix/audio, MCP.
- `rust/app/assets/` — command surface snapshot (drives `--help`, usage errors and MCP schemas) and `.als` templates.
- `rust/app-cases/` — recorded CLI invocations with expected output, replayed by `cargo test`.
- `rust/audio-analysis-rs/` — transient onset detection used by `rust/app`.
- `remote_script/AbletonCliRemote/` — Remote Script server, handlers, validators, backend (Python 3.11, inside Live).
- `tests/` — pytest suite for the Remote Script, Rust/Python parity and docs hygiene.
- `tools/` — Remote Script runtime check and latency probe.
- `docs/computer-use/` — GUI gap list and playbooks.

## Command Rules

- Use `uv run ...` for Python tools. `ableton-cli` on `PATH` is an installed binary: after a source edit, run `cargo install --path rust/app`, or call the build in `rust/app/target/` directly.
- The CLI does not load dynamic Python plugins.
- Put global options before the subcommand: `ableton-cli --output json doctor`.
- Use `--output json` for automation and tests.
- Keep the JSON envelope (`ok`, `command`, `args`, `result`, `error`) and exit codes stable unless the task intentionally changes the contract.
- Discover browser targets. Do not hard-code catalog URIs, pack names, locale paths, or user libraries.
- Prefer stable selectors and refs.
- Keep docs and `rust/app/assets/command_surface_snapshot.json` in sync with source changes.

## Public Contracts

These are public:

- README and `docs/reference.md` command surface and documented command behavior.
- JSON envelope.
- Exit codes and error codes.
- TCP JSONL protocol envelope and version behavior.
- `rust/app/assets/command_surface_snapshot.json` and the MCP tools built from it.
- Action names and mappings in `docs/skills/skill-actions.md`.

For an intentional contract change:

1. Add or update the tests.
2. Update the implementation.
3. Update user and skill docs.
4. Update `rust/app/assets/command_surface_snapshot.json` and the affected `rust/app-cases/`.
5. Update `docs/skills/skill-actions.md` when command docs or mappings change.

Never change a recorded case to hide drift.

## Remote Script

- Keep CLI and Remote Script protocol behavior explicit and version aware.
- Validate arguments before mutating Live state.
- Return structured errors with actionable hints.
- Keep handlers small. Put reusable selection, validation, and Live access in helpers.
- Tests must not need a running Live instance unless they target integration.
- New commands need registry/capability updates, CLI specs, protocol and backend tests, and contract artifacts.

## Ableton Safety

Commands can change the user's Live Set.

- Before mutating a running set, run the preflight:

      ableton-cli --timeout-ms 15000 --output json wait-ready
      ableton-cli --timeout-ms 15000 --output json doctor
      ableton-cli --timeout-ms 15000 --output json tracks list

- Use `--read-only` for inspection when it fits.
- Use `--plan` or `--dry-run` where supported.
- Prefer explicit selectors over the current selection.
- Ask before `song new`, deletes, file replacement, routing changes, export, save, or mastering apply, unless the task already authorizes them.

## Computer Use

Use the CLI first. Use Computer Use when the CLI cannot do the step, or when the GUI is clearly the better path for a one-off visual task. Use the CLI for native Live parameters. Use the GUI for documented gaps, plug-in presets, sound design, Configure, modulator mapping, arrangement automation, and saving in the open set.

- Follow `docs/computer-use/`. Report GUI-only steps in the handoff. No silent fallback.
- Add new gaps and procedures to `docs/computer-use/` and link them from its README.

## Audio Analysis

- The `ffmpeg` engine needs `ffmpeg` and `ffprobe` on `PATH`.
- Keep the explicit `CONFIG_INVALID` failure when either is missing.
- Do not add fallback analyzers or skip metrics silently.

## Security

- The Remote Script protocol is local TCP JSONL on `127.0.0.1:<port>` with no authentication.
- Never expose, forward, or bind that port to untrusted networks.
- Write commands are equivalent to direct user operation in Live.
- Do not log secrets, private absolute paths, or large payloads unless a test fixture or diagnostic needs them.
- Tests and tools do not use the network unless the task requires it.

## Validation

Run checks that match the change. For broad, risky, packaging, or contract changes, run the full gate:

    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo build --release --bins
    uv run ruff check remote_script tests tools
    uv run ruff format --check remote_script tests tools
    uv run python tools/check_remote_script_runtime.py
    uv run pytest

For packaging or CI changes, also check the built binary:

    rust/app/target/release/ableton-cli --help
    rust/app/target/release/ableton-cli --version

If you skip a check, say why.

## Handoff

Report:

- changed files and why;
- public contract impact;
- checks run and results;
- checks skipped and why;
- Live verification that still needs a human.
