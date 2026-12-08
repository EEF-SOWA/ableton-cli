# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Phase:** Wave 1 partly landed (claimed in `rust/MAP.md`, still open).
- **Replay:** `809/810` against `rust/app` (`rust/app-cases/replay-report.md`). The one failure, `example-210-screenshot`, also fails on the unmodified original: it recorded a Live window that is not on screen now. Never re-record it to hide this.
- **Fallback rate:** `97.8%` (`792/810`). Native routes (18 cases): `--version`, `shortcuts`, `config init|show|set`, with the root options that precede them.
- **Already gated unit:** `rust/audio-analysis-rs` (`onset_candidates`, 18/18 gate, 432/432 cases).
- **Wave 1 left:** `device_profiles`, command-table behavior (`--plan`, `--dry-run`, `--require-confirmation`), `--compact`, log files, help and usage-error text. Today `rust/app/src/runtime.rs` and `commands.rs` return `None` for each of these, so the original answers them (ADR-009).
- **Next wave / unit:** finish Wave 1 as the routes of Wave 2 need it, then **Wave 2** (TCP JSONL v3 client).

## How the native routes run
- `main.rs` calls `runtime::run` before the clap front door. `RUST_ANYTHING_UNIT_CORE=original` sends those routes back to the original.
- To prove a case ran in Rust, set `RUST_ANYTHING_FALLBACK_LOG=<file>`: a native case leaves the file empty, a fallback adds one line.
- `app replay` needs `--build <path to rust/app/target/debug/ableton-cli>`. Without it the original is replayed.
- Differential check used for Wave 1: the original and `rust/app` ran over 626 argv/env/file variants of these routes inside a temp `HOME` through `./rust/safe-env.sh`, comparing stdout, stderr, exit code and written files (0 mismatches, 510 answered natively). The script is not committed.

## Critical Safety Rule
Always run `rust-anything app record`, `app replay`, `app front-door`, `app wire`, and `app lift` through `./rust/safe-env.sh`:
```sh
./rust/safe-env.sh rust-anything app replay .
```
`safe-env.sh` isolates `HOME` (`/tmp/ableton-cli-isolated-home`), forces `ABLETON_CLI_PORT=19999` and `ABLETON_CLI_TIMEOUT_MS=150`, and shadows `osascript`, `screencapture`, `open`, and `agent-desktop` via `rust/isolated-bin/` so recorded `README.md` examples can never touch a running Ableton Live session or the user's real `$HOME`.

## Key Files
- Plan & claims: `rust/MAP.md`
- Measured crate map: `rust/PORT_MAP.md`
- Decisions (ADRs): `rust/DECISIONS.md`
- Domain glossary: `rust/GLOSSARY.md`
- Dependency research: `rust/research/{platformdirs,macos-automation,liveset-xml,mcp}.md`
- Last replay report: `rust/app-cases/replay-report.md`
- Skill to load next: `rust-anything` (`whole-app.md` + `languages/python.md`)
