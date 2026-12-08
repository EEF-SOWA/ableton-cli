# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Phase:** Wave 1 & Wave 2 complete (`adb99dc`); Wave 5 in progress (`transport` landed in `4605371`).
- **Replay:** `809/810` measured on `adb99dc` (`rust/app-cases/replay-report.md`). On `4605371`, full replay reported `807/810` because `SHELL=/bin/zsh` caused Typer fallback cases `example-105-install-completion` / `example-106-show-completion` to detect zsh; `example-210-screenshot` also fails on the unmodified original (no Live window on screen). Never re-record it to hide this.
- **Fallback rate:** `95.1%` (`770/810`) measured on `adb99dc` (40 native cases; `4605371` adds `transport` 12 commands, clean replay rate pending).
- **Already gated unit:** `rust/audio-analysis-rs` (`onset_candidates`, 18/18 gate, 432/432 cases).
- **Wave 5 WIP worktrees (stopped on 429 quota, uncommitted):**
  - `subagent-Wave5-song-and-tracks-porter-self-b1229677`: `song_cmds.rs`, `tracks_cmds.rs`
  - `subagent-Wave5-mixer-and-master-porter-self-4c80e0b4`: `master_cmds.rs`, `mixer_cmds.rs`
  - `subagent-Wave5-scenes-and-return-tracks-porter-self-ae433834`: `return_tracks_cmds.rs`, `scenes_cmds.rs`
- **Next wave / unit:** Verify, commit, and merge the 3 Wave 5 WIP branches into `main`, then continue remaining Wave 5 groups (`track`, `clip`, `arrangement`, `device`, `effect`, `synth`, `session`, `browser`, `lom`, `batch`), and review/merge Codex Waves 3, 4, and 6 worktrees.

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
