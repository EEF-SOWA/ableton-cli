# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Branch / HEAD:** `main` @ `c6ebbd7` (`rust/app/Cargo.toml` dependencies: `clap`, `flate2`, `quick-xml`, `serde`, `serde_json`, `toml`).
- **Completed Waves:**
  - **Wave 0 (`rust/audio-analysis-rs`):** `onset_candidates` gated (18/18 gate, 432/432 cases).
  - **Wave 1 (Core Runtime):** `errors` (9 `ExitCode`s), `output`, `config`, `shortcuts`, `compact`, `device_profiles`, `command_registry` (358 descriptors + 7 aliases), `--plan`/`--dry-run`/`--require-confirmation`, `--log-file`.
  - **Wave 2 (TCP & Installers):** `TcpJsonlTransport` / `RecordingTransport` / `ReplayTransport`, `capabilities`, `build.rs` static embedding (`remote_script/AbletonCliRemote/` + `SKILL.md`), `platform_paths`, `doctor` (11 checks + macOS dialog check), `installer`, `plugins` (`list|sync|info`, ADR-003), `ping`, `wait-ready`, `completion`.
  - **Wave 3 (`set` / `.als`):** `rust/app/src/{liveset/,liveset_cmds.rs}` — all 11 subcommands (`inspect`, `lint`, `diff`, `plugins list` via `/usr/bin/sqlite3`, `automation write|shape`, `tempo set`, `locators replace`, `group create`, `clip replace-audio`, `follow-action`).
  - **Wave 5 (Core RPC across all 23 groups):** `transport`, `song` (excl. `build`/`undo-step`), `tracks`, `track`, `mixer` (excl. `audit`), `master`, `scenes`, `return-tracks`, `return-track`, `effect`, `synth`, `lom`, `arrange`, `clip-edit`, `rack`, `view`, `record`, `session` (`info`/`snapshot`/`stop-all-clips`/`diff`), `browser` (all 10), `device` (all 17 incl. `alias:` + `learn`), `arrangement` (all 22), `clip` (44 core RPC/envelope/note/prop subcommands), `batch` (`run` + `stream`).
  - **Wave 6 (macOS GUI):** `rust/app/src/{gui/,gui_cmds.rs}` — `live-dialog`, `live-menu`, `live-set`, `plugin-window`, `screenshot`, and `install-remote-script --restart-live` (isolated macOS CoreGraphics/CoreFoundation/ApplicationServices FFI + RAII `CFRelease` guards).
- **Verified Checks on `c6ebbd7`:**
  - `cd rust/app && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`: **100/100** unit tests passed, **0** clippy warnings.
  - Mock TCP & fixture differential checks: **19/19** combined Wave 3/6 + **38/38** Wave 5 batch 3 + **89/89** Wave 5 batch 2 + **254/254** Wave 5 batch 1 (0 mismatches).
  - Full replay (`./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"`): **809/810 passed**, fallback rate **49.1%** (`398/810`, **412 native cases**). Only failing case is pre-existing `example-210-screenshot` (also fails on unmodified Python when no `Live` window is on screen).

---

## Ordered Next-Agent Checklist

### 1. Wave 4 — Audio Analysis, Remix & `clip cut-to-drum-rack` (High Priority)
- **Scope:** `src/ableton_cli/audio_analysis/` (remaining `transient.py`, `io.py`, `groove.py`), `src/ableton_cli/remix/`, `commands/audio.py`, `commands/remix.py`, plus `clip cut-to-drum-rack` (~51 example cases / 101 total).
- **Reuse:** Link `rust/audio-analysis-rs` as a path dependency (or integrate cleanly) matching ADR-006; invoke `ffmpeg` / `ffprobe` subprocesses and keep explicit `CONFIG_INVALID` when either binary is missing from `PATH` (no silent fallback analyzers).
- **Codex worktree note:** `~/.codex/worktrees/wave4-audio/ableton-cli` (`codex/wave4-audio`, base `65fecaf`) has only an untracked 320B stub `rust/audio-rs/` (0 commits ahead) — safe to implement directly on `main` or `share` worktree without assuming anything finished there.

### 2. Wave 5 — Deferred Local / Theory / Capture / Streaming Subcommands
Before Wave 8 cutover, port the remaining Python-fallback subcommands (all return `None` in `parse` today per ADR-009):
- `song build` (multi-step spec compiler) and `mixer audit` (`mix_audit.py`).
- `session capture`, `session capture-tracks`, `session capture-direct`, `session capture-mix`, `session watch`, `session events`.
- `--pattern` mini-notation (`src/ableton_cli/pattern_notation.py`, `arrangement clip create --pattern`, `clip notes add --pattern` e.g. `example-360-clip.toml`).
- `clip chords set`, `clip melody set` (`_theory_commands.py`).
- `clip notes {import-midi, export-midi, groove extract, transpose-in-scale, arpeggiate, euclidean, ratchet, retrograde, apply-groove, analyze}` (note MT19937 `random.Random(seed)` / SMF / chord-analysis parity if deterministic outputs are asserted).
- Intentional exception decisions for cutover: `song undo-step` (`song.py:134` TypeError -> exit 99 recorded in `example-253/254-song`) and `example-196/198-live-set` (exit 99 uncaught `OSError` stderr traceback under `isolated-bin`).

### 3. Wave 7 (Phase 2) — `ableton-cli-mcp`
- Port `src/ableton_cli/mcp_server/` (~886 LOC) as a second binary in `rust/app` communicating over stdio JSON-RPC and spawning the sibling Rust `ableton-cli` binary (see `rust/research/mcp.md`).

### 4. Wave 8 — `rust-anything app lift` & Cutover
- Implement native root `--help`, subcommand `--help`, `--install-completion`/`--show-completion`, and Click-parity usage error formatting so `fallback` drops to **0%** and `original.rs` / Python CLI dependency can be removed via `rust-anything app lift`.
- Clean up `shortcut:` items in `rust/app/src/remote.rs` (Python float formatting below `1e-4` in `sample_meter` and stderr traceback handling if desired).
- Resolve `example-210-screenshot` with the user (re-record with a visible Live window vs remove/update expectation).

### 5. Housekeeping & Human Verification Required
- **Worktree cleanup (ASK USER FIRST — destructive git action):**
  - 9 integrated subagent worktrees remain under `agent worktrees/` (`subagent-Wave3-liveset-porter-self-43472a15`, `subagent-Wave5-{arrangement,batch,clip,device,mixer-and-master,scenes-and-return-tracks,song-and-tracks}-*`, `subagent-Wave6-gui-porter-self-85b2963d`).
  - 3 empty/stub Codex worktrees remain under `~/.codex/worktrees/{wave3-liveset,wave4-audio,wave6-gui}/ableton-cli`.
- **Manual E2E tests pending a human with Ableton Live open:**
  - Wave 2 / Wave 5 live RPC verification against real Ableton Live 12.4.6 (`127.0.0.1:8766`, preflight + non-destructive read + controlled write checks).
  - Wave 3 opening Rust-written `.als` files in Ableton Live to confirm real DAW compatibility beyond `set inspect`/`set lint`.
  - Wave 6 live macOS GUI verification (`osascript`, `screencapture`, `live-dialog`, `live-menu`, `live-set`, `plugin-window`, `screenshot`, `install-remote-script --restart-live`).

---

## Critical Safety & Harness Rules
- **NEVER run `rust-anything app record|replay|front-door|wire|lift` directly!** ALWAYS wrap with `./rust/safe-env.sh`:
  ```sh
  ./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"
  ```
  `safe-env.sh` isolates `HOME` (`/tmp/ableton-cli-isolated-home`), forces `ABLETON_CLI_PORT=19999` and `ABLETON_CLI_TIMEOUT_MS=150`, and shadows `osascript`, `screencapture`, `open`, and `agent-desktop` via `rust/isolated-bin/`.
- **Differential harnesses:** Invoke `.venv/bin/ableton-cli` (under `./rust/safe-env.sh`) instead of `uv run ableton-cli` to avoid macOS `CFPropertyListCreateFromXMLData()` stderr warnings polluting stderr comparisons.
- **Public build:** Rebuild `rust/app/target/debug/ableton-cli` (`cd rust/app && cargo build`) before every `app replay`.
- **Tracked vs untracked docs:** Root `PROGRESS.md` and `HANDOFF.md` are intentionally untracked; do NOT commit them unless asked. Commit tracked updates (`rust/MAP.md`, `rust/HANDOFF.md`, `rust/app-cases/replay-report.md`, `rust/app/**`).

## Key References
- Plan & ADRs: `rust/MAP.md`, `rust/DECISIONS.md`, `rust/GLOSSARY.md`, `rust/PORT_MAP.md`
- Dependency research: `rust/research/{platformdirs,macos-automation,liveset-xml,mcp}.md`
- Last replay report: `rust/app-cases/replay-report.md`
- Skill: `rust-anything` (`whole-app.md` + `languages/python.md`)
