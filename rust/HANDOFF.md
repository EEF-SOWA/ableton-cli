# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Phase:** Foundation & Front Door complete (Checkpoint 0).
- **Replay:** `810/810` cases passed (`rust/app-cases/replay-report.md`).
- **Fallback rate:** `100.0%` (`810/810` falling back to `.venv/bin/ableton-cli`).
- **Already gated unit:** `rust/audio-analysis-rs` (`onset_candidates`, 18/18 gate, 432/432 cases).
- **Next wave / unit:** **Wave 1** — Core runtime (`errors`, `output`, `config`, `shortcuts`) wired into `rust/app` (`--version`, `shortcuts`, `config`) to drop the fallback rate below 100%.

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
