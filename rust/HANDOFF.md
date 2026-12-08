# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Phase:** Wave 1 and Wave 2 complete in `rust/app`.
- **Replay:** `809/810` against `rust/app` (`rust/app-cases/replay-report.md`). The one failure, `example-210-screenshot`, also fails on the unmodified original: it recorded a Live window that is not on screen now. Never re-record it to hide this.
- **Fallback rate:** `95.1%` (`770/810`). 40 recorded cases now run natively in Rust: `--version`, `shortcuts`, `config init|show|set`, `ping`, `wait-ready`, `doctor`, `install-remote-script`, `install-skill`, `completion`, `plugins list|sync|info`, plus `--plan`, `--dry-run`, `--require-confirmation`, `--compact`, `--log-file`, `--record`, `--replay`.
- **Already gated unit:** `rust/audio-analysis-rs` (`onset_candidates`, 18/18 gate, 432/432 cases).
- **Wave 1/2 notes:** Help/usage-error text stays with the original until Wave 8 cutover; `install-remote-script --restart-live` (when target dirs exist and not `--dry-run`) falls back until Wave 6 lands; `plugins` falls back if `plugins.toml` has managed entries (ADR-003).
- **Next wave / unit:** **Wave 5** (214 remote command groups on top of the new `client::AbletonClient`), plus reviewing/merging Waves 3, 4, and 6 worktrees once complete.

## How the native routes run
- `main.rs` calls `runtime::run` before the clap front door. `RUST_ANYTHING_UNIT_CORE=original` sends those routes back to the original.
- To prove a case ran in Rust, set `RUST_ANYTHING_FALLBACK_LOG=<file>`: a native case leaves the file empty, a fallback adds one line.
- `app replay` needs `--build <path to rust/app/target/debug/ableton-cli>`. Without it the original is replayed.
- `build.rs` embeds `remote_script/AbletonCliRemote/` and `skills/ableton-cli/SKILL.md` into the binary (ADR-001).

## Critical Safety Rule
Always run `rust-anything app record`, `app replay`, `app front-door`, `app wire`, and `app lift` through `./rust/safe-env.sh`:
```sh
./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"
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
