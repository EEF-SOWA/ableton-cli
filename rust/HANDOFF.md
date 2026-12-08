# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Phase:** Wave 1 & Wave 2 complete (`adb99dc`); Wave 5 core RPC port complete across all 23 command groups (`transport`, `song`, `tracks`, `track`, `clip`, `arrangement`, `device`, `effect`, `synth`, `mixer`, `master`, `scenes`, `session`, `browser`, `return-tracks`, `return-track`, `lom`, `arrange`, `clip-edit`, `rack`, `view`, `record`, `batch`).
- **Replay:** `809/810` (`rust/app-cases/replay-report.md`). The one failure, `example-210-screenshot`, also fails on the unmodified original: it recorded a Live window that is not on screen now. Never re-record it to hide this.
- **Fallback rate:** `54.7%` (`443/810`, **367 native cases**).
- **Already gated unit:** `rust/audio-analysis-rs` (`onset_candidates`, 18/18 gate, 432/432 cases).
- **Wave 5 intentionally deferred (stay on original per ADR-009):** `song build`, `song undo-step`, `mixer audit`, `session capture|capture-tracks|capture-direct|capture-mix|watch|events`, `arrangement clip create --pattern`, `clip cut-to-drum-rack`, `clip chords set`, `clip melody set`, `clip notes {add --pattern,import-midi,export-midi,groove extract,transpose-in-scale,arpeggiate,euclidean,ratchet,retrograde,apply-groove,analyze}`, and CLI help/usage traps (Wave 8).
- **Note on paused subagent worktrees:** All Wave 5 subagent deliverables have been integrated into `main`; leave/delete old subagent worktrees only when desired.
- **Next wave / unit:** Merge and wire Codex Waves 3 (`.als` `liveset`), 4 (`audio` / `remix`), and 6 (`gui` automation), then Wave 7 (`ableton-cli-mcp`) and Wave 8 (lift & cutover).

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
