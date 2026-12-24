# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-24)
- **Rust-only cutover:** the Python CLI (`src/ableton_cli/`), its tests, generators and quality harness are removed. The repository is the Rust CLI/MCP (`rust/app`, `rust/audio-analysis-rs`, root Cargo workspace) plus the Python 3.11 Remote Script (`remote_script/`, tested by `tests/`).
- **Moved:** `command_surface_snapshot.json` and `group_track_template.xml` are in `rust/app/assets/`. `rust/audio-analysis-rs` is pure Rust (no PyO3) and replays its recorded cases in `cargo test`.
- **Plugins:** dynamic Python plugins are not supported (ADR-003); there is no Python CLI to fall back to.
- **Reference source:** `src/ableton_cli/...` paths in Rust comments and in the port history below name the original Python files. Read them with `git show c2659e8:<path>`.
- **`rust/app-cases/` is now the oracle:** it can no longer be re-recorded from Python. Replay it; edit a case by hand only for an intentional contract change.

## Port History (as of 2026-12-09)
- **Branch / HEAD:** `main` (Waves 0–8 landed — standalone pure-Rust `ableton-cli` and `ableton-cli-mcp`; `rust/app/Cargo.toml` dependencies unchanged: `audio-analysis-rs`, `clap`, `flate2`, `quick-xml`, `serde`, `serde_json`, `toml`; added `[[bin]] name = "ableton-cli-mcp"`).
- **Completed Waves:**
  - **Wave 0 (`rust/audio-analysis-rs`):** `onset_candidates` gated (18/18 gate, 432/432 cases).
  - **Wave 1 (Core Runtime):** `errors` (9 `ExitCode`s), `output`, `config`, `shortcuts`, `compact`, `device_profiles`, `command_registry` (358 descriptors + 7 aliases), `--plan`/`--dry-run`/`--require-confirmation`, `--log-file`.
  - **Wave 2 (TCP & Installers):** `TcpJsonlTransport` / `RecordingTransport` / `ReplayTransport`, `capabilities`, `build.rs` static embedding (`remote_script/AbletonCliRemote/` + `SKILL.md`), `platform_paths`, `doctor` (11 checks + macOS dialog check), `installer`, `plugins` (`list|sync|info`; `install|update|uninstall` run the offline checks and plan/dry-run, then return NOT_IMPLEMENTED, ADR-003), `ping`, `wait-ready`, `completion`.
  - **Wave 3 (`set` / `.als`):** `rust/app/src/{liveset/,liveset_cmds.rs}` — all 11 subcommands (`inspect`, `lint`, `diff`, `plugins list` via `/usr/bin/sqlite3`, `automation write|shape`, `tempo set`, `locators replace`, `group create`, `clip replace-audio`, `follow-action`).
  - **Wave 4 (`audio`, `remix`, `clip cut-to-drum-rack`):** `rust/app/src/{audio_engine/,remix/,remix_cmds.rs}` linking `rust/audio-analysis-rs` (`pyo3` optional, `4d84637`) — all `audio` (`transient analyze`, `groove extract`, `render`, `asset`, `sections`, `beatgrid`, `analyze`, `stems`), all `remix` (`init`, `inspect`, `set-target`, `plan`, `arrange`, `apply`, `import-assets`, `generate`, `vocal-chop`, `qa`, `export-plan`, `mastering *`, explicit `NOT_IMPLEMENTED` stubs), and `clip cut-to-drum-rack`.
  - **Wave 5 (All 23 RPC groups + deferred theory/SMF/pattern/capture/streaming/`song build`/`mixer audit`):**
    - Core RPC across all 23 groups in `rust/app/src/{remote,refs,notes,*_cmds,clip_cmds/}.rs`.
    - `rust/app/src/clip_theory/` (`mod.rs`, `pattern.rs`, `midi.rs`, `chord_analysis.rs`, `groove_apply.rs`, `cmds.rs`): `--pattern` mini-notation (`clip notes add --pattern`, `arrangement clip create --pattern`), `clip chords set`, `clip melody set`, `clip notes {import-midi, export-midi, groove extract, transpose-in-scale, arpeggiate, euclidean, ratchet, retrograde, apply-groove, analyze}`. (`clip {chords,melody} set --mode replace` runs fully in Rust since ADR-012.)
    - `rust/app/src/session_live/` (`mod.rs`, `events.rs`, `watch.rs`, `capture.rs`, `cmds.rs`): `session {capture, capture-tracks, capture-direct, capture-mix, watch, events}`.
    - `rust/app/src/{song_build.rs, mix_audit.rs}` + `remix/harmony.rs` (`progression_notes_with_rhythm`): `song build` and `mixer audit`. `song build` also repairs the upstream `list_tracks`/`list_scenes` bug (real `tracks_list`/`scenes_list` RPCs), sends `track_ref` in the `set_track_name` step, and is idempotent: it compares the current scale, clip length and clip notes, skips matching work, resizes with `clip_loop_set` when the length differs, and rejects notes that start past the clip length. (`song undo-step` runs fully in Rust since ADR-012.)
  - **Wave 6 (macOS GUI):** `rust/app/src/{gui/,gui_cmds.rs}` — `live-dialog`, `live-menu`, `live-set`, `plugin-window`, `screenshot`, and `install-remote-script --restart-live` (isolated macOS CoreGraphics/CoreFoundation/ApplicationServices FFI + RAII `CFRelease` guards).
  - **Wave 7 (`ableton-cli-mcp`):** `rust/app/src/{mcp/{mod,guide,tools,server}.rs,bin/ableton_cli_mcp.rs}` + `[[bin]] name = "ableton-cli-mcp"` — embeds `tests/snapshots/command_surface_snapshot.json` for all 347 tools (296 default-exposed), stdio JSON-RPC, spawns sibling `ableton-cli` with SIGINT 10s grace.
  - **Wave 8 (Help/Usage Parity & Standalone Lift):** `rust/app/src/cli_surface.rs` (native `--help`, `--install-completion`/`--show-completion`, Click/Rich usage errors), ADR-012 (6 exit-99 fixes in Python + Rust), ADR-013 (`example-210-screenshot` removed -> 809 deterministic cases), ADR-014 (standalone pure-Rust lift removing `original.rs`, `cli.rs`, `units/`, and `RUST_ANYTHING_UNIT_CORE`).
- **Verified Checks on Wave 8:**
  - `cd rust/app && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cargo build --bins`: **183 passed** (3 suites: 167 `ableton-cli` unit + 15 `ableton-cli-mcp` unit + `app_cases_match_pure_rust_binary` running all **809/809** recorded cases), **0** clippy warnings, both binaries built cleanly as standalone Rust.
  - Release build & cutover (`cd rust/app && cargo build --release --bins`): `ableton-cli` (`8.7M`, arm64) and `ableton-cli-mcp` (`4.0M`, arm64) installed into `~/.local/bin/`; `app replay` on release binary **809/809 passed** (`0.0%` fallback); startup `--version` avg `14.3ms` vs Python `268.6ms` (**18.8x faster**), `shortcuts --limit 5` avg `15.7ms` vs `92.7ms` (**5.9x faster**); `ableton-cli` (`wait-ready`, `doctor` 11/11) and `ableton-cli-mcp` (`initialize`, `tools/call tracks_list`, `tools/call track_volume_get`) verified from `PATH` against live Ableton Live 12.4.6.
  - Full Python gate: `uv run python -m ableton_cli.dev_checks && uv run ruff check . && uv run ruff format --check .`: **1987 passed**, lint clean, 443 files formatted.
  - Smoke check: `ableton-cli --version` (`0.6.0`), `ableton-cli --help`, `ableton-cli song --help`.
- **Live verification against Ableton Live 12 Suite (2026-12-09, scratch Untitled set, Remote Script 0.6.0, protocol 3):**
  - Read paths byte-identical between Rust and Python: `doctor` 11/11 PASS, `tracks list`, `song info`, `session snapshot`, `mixer audit`; `wait-ready` differs only in `elapsed_ms`.
  - Writes on the scratch set: `clip notes add --pattern` (identical note arrays), `clip notes arpeggiate --mode random --seed` on a 4-note chord (seed 42 reproducible, seed 7 differs, Rust == Python), `song build --plan` (identical plans) and apply (11 steps), rerun reports `in_sync: true` with zero steps.
  - `session capture-direct` interrupted with SIGINT at 2/4/6/8 s: exit 130, temporary track deleted, transport stopped, in both binaries.
  - MCP: `initialize` (protocolVersion 2025-11-25), `tools/list` (296 tools), `tools/call tracks_list` against real Live.
  - GUI state matched the CLI state (`screencapture`; `agent-desktop` 1.3.1 verified).
  - **Extended Live E2E with pure Rust binary + `agent-desktop` (2026-12-09):**
    - Wave 5 / Wave 8 RPCs: `tracks create midi`, `track name set`, `clip create`, `clip chords set --mode replace`, `clip melody set --mode replace`, `song undo-step begin/end` + `song undo`, `track routing {input,output} {get,set}`, `clip delete`, `tracks delete` all passed. `song save`, `song export audio`, and `song new` return `INVALID_ARGUMENT` (`reason: not_supported_by_live_api`) because Live 12.4.6's LOM does not expose those three APIs.
    - Wave 3 real-DAW `.als` compatibility: `set tempo set` (137 BPM), `set locators replace` (`Intro` @ 0.0, `Drop` @ 32.0), and `set group create` (`E2E-Group` over tracks 0, 1 — both Rust & Python outputs) all passed `set lint` (0 errors/warnings) and opened cleanly in Ableton Live 12.4.6 (`song info` tempo `137.0`, `arrangement locator list`, `tracks list` `E2E-Group` at index 0). Fixed via shared `src/ableton_cli/liveset/ops/group_track_template.xml` + member `AudioOut/GroupTrack` routing.
    - Wave 6 macOS GUI: `screenshot` (`--window Live` 3024x1900 PNG, `--region 0,0,400,300` 800x600 PNG), `live-dialog status`, `live-menu list`, `live-menu group`/`ungroup` (fixed index + LOM flag post-check; verified live on auto-numbered `1-MIDI`/`2-MIDI` tracks), `live-menu freeze`/`unfreeze` (on `3-Audio`), `plugin-window open`/`toggle` (`AUDynamicsProcessor` AUv2 verified via `agent-desktop list-windows`), `live-set open` / `live-set save` (inside Project folder, mtime updated) / `live-set restart --save --yes`, and `install-remote-script --yes --restart-live` (`doctor` 11/11 PASS) all verified.

---

## Ordered Next-Agent Checklist

### 1. Cutover & Housekeeping (Complete except optional live/packaging steps)
- **Worktree cleanup:** Done — all 20 integrated wave worktrees (17 subagent + 3 Codex wave worktrees) and their temporary branches were removed.
- **Release build & `~/.local/bin` cutover:** Done (2026-12-09) — `~/.local/bin/{ableton-cli,ableton-cli-mcp}` now point to the standalone Rust release binaries.
- **Manual E2E tests that need Ableton Live open (status per item):**
  - Wave 2 / Wave 5 / Wave 7 / Wave 8 live RPC & MCP verification: **done 2026-12-09** (including destructive `tracks delete`/`clip delete`, routing changes, `song undo-step`, `clip {chords,melody} set --mode replace`; `song save`/`song export audio`/`song new` confirmed `not_supported_by_live_api` in Live 12.4.6).
  - Wave 3 real-DAW `.als` compatibility: **done 2026-12-09** (`set tempo set`, `set locators replace`, and `set group create` all verified in real Ableton Live 12.4.6).
  - Wave 6 live macOS GUI verification: **done 2026-12-09** (`screenshot`, `live-dialog`, `live-menu`, `plugin-window`, `live-set open/save/restart`, `install-remote-script --yes --restart-live`).

### 2. Plug-in Configure, presets and LFO mapping (ported 2026-12-15)
- `set plugins params|configure|preset`, `set modulator map` and `set automation write --target device.<i>.param.<id>` are in Rust: `rust/app/src/liveset/{plugin_scan.rs,ops/plugin_params.rs,ops/modulators.rs}`, `plugins_db::vst3_module_path`. Plug-ins load in-process through CoreFoundation/AudioToolbox FFI and the VST3/VST2 ABIs (macOS only; other OSes return `UNSUPPORTED_OS`).
- Differential check vs `.venv/bin/ableton-cli` on synthetic sets: stdout and written `.als` byte-identical for real loads of AUDynamicsProcessor, Apogee Clearmountain Domain (`.aupreset` load), FabFilter Pro-Q 3 (VST3), Serum (VST2), Apogee Clearmountain Phases (`.vstpreset` load) and a Serum `.fxp` into both bank-chunk and parameter-value VST2 state, plus error paths.
- Live E2E (2026-12-17, Live 12.4.6 Suite, headless): a set saved by Live with Serum VST2/AU/VST3, Pro-Q 3, LFO, Phases, Domain and AUDynamicsProcessor went through 10 chained offline steps (configure, automation write on `device.0.param.2`, LFO map slots 1-2, `.aupreset`/`.vstpreset`/`.fxp` loads). Rust == Python at every step except the Serum `.fxp` chunk, which Serum makes differently on every run. Live opened the result without dialogs; configured names, kinds, choice items and values matched, Pro-Q's automated parameter reports `automation_state: playing`, and the LFO shows `Band 1 Gain` in slot 1 with the slot-2 modulation marker on track 4's volume.
- VST3 scans now connect the component and a separate controller through `IConnectionPoint` (Python and Rust), as hosts do: Phases reported 0 parameters before and now reports the same 45 IDs Live configures.
- Review fixes (2026-12-17, advisor review of 7dd6071/a44eb31/2b46cb8): `set plugins list` on a corrupt or schema-less DB now returns Python's `INVALID_ARGUMENT` instead of exit 99; sqlite3 CLI errors are reduced to Python's `sqlite3.Error` text; a symlinked `--db` is canonicalized before the `-wal` check; Python escapes the DB URI; both report a fixed `not an Audio Unit preset: the file is not a property list` (Rust also rejects OpenStep plists); the VST2 `effSetChunk` buffer outlives `effClose`; AU choice values never print `-0.0`; `hex_decode` and `bytes_repr` follow `bytes.fromhex`/`repr`; the AU parameter-list size is rounded to whole IDs. Known limit left as a `shortcut:` comment: the VST3 host cannot allocate `IMessage`.
- Apogee Clearmountain Domain (AU) sometimes gains one extra configured parameter when Live opens a set (`EQPreRevMidFreq` or `EQPreDelayMidFreq`; 3 of 13 opens, never on reopen of the same file in a row). It is not caused by the written XML: Live re-saved a configured set with a byte-identical `ParameterList` (only Live's own `AuPreset Id` renumbered). The plug-in touches a parameter while loading and Live adds touched parameters to a configured list. No fix needed.
- Transport did not run in headless mode (`is_playing` false right after `transport play`), so LFO modulation was checked visually.
- Plug-in DB reads (`plugins_db::sqlite3`) use a `file:` URI with `mode=ro&immutable=1` when no `-wal` file exists: macOS `/usr/bin/sqlite3 -readonly` (and `mode=ro`) fail with `unable to open database file (14)` on Live's WAL DB after Live quits and removes `-wal`/`-shm`. This also fixed `set plugins list` with Live closed.
- Known message difference: a non-plist `.aupreset` reports `not an Audio Unit preset: the file is not a property list` instead of Python's plistlib exception text.

---

## Critical Safety & Harness Rules
- **NEVER run `rust-anything app record|replay|front-door|wire|lift` directly!** ALWAYS wrap with `./rust/safe-env.sh` (only `replay` still applies: `record` needs the removed Python CLI):
  ```sh
  ./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"
  ```
  `safe-env.sh` isolates `HOME` (`/tmp/ableton-cli-isolated-home`), forces `ABLETON_CLI_PORT=19999` and `ABLETON_CLI_TIMEOUT_MS=150`, and shadows `osascript`, `screencapture`, `open`, and `agent-desktop` via `rust/isolated-bin/`.
- **Public build:** Rebuild `rust/app/target/debug/ableton-cli` (`cd rust/app && cargo build`) before every `app replay`.
- **Single source of truth:** Keep port status in tracked `rust/HANDOFF.md` and `rust/MAP.md` only (untracked root duplicates removed).

## Live-Test Gotchas (2026-12-09)
- **SIGINT needs job control:** a background job started from a non-interactive shell ignores SIGINT. Run `set -m` in the same bash command before backgrounding, then `kill -INT $pid` and `wait $pid`.
- **zsh does not word-split variables:** loops that pass multi-word commands (`$c`) must run under bash, or spell the commands out.
- **`clip notes get` only returns notes inside the clip loop.** Notes stored past `loop_end` are invisible until `clip loop set --start 0 --end <n> --enabled true` widens it; this is not data loss.
- **`osascript` / System Events is blocked** in the sandbox (`privilege violation`), and the `agent-desktop` MCP may not be loaded. Use `screencapture` and crop with `sips` for GUI checks.
- **`ps` is blocked** (`PermissionError: [Errno 1]`), which is why the two completion replay cases fail inside the sandbox.
- **pytest needs no TMPDIR workaround anymore:** `tests/conftest.py` restores `mkdir(exist_ok=True)` when `CODEBUDDY_BROKERED_FS_HOOK_ENABLED=1`, because the broker drops `exist_ok` semantics and `TempPathFactory` relies on it.
- **Scratch set used for live verification:** Untitled, `1-MIDI`, `2-MIDI`, `3-Audio`, `4-Audio`, `Bass`, `Pad`; tempo 128, F# Minor; `song build --plan` on the test spec reports `in_sync: true` with zero steps.

## Key References
- Plan & ADRs: `rust/MAP.md`, `rust/DECISIONS.md`, `rust/GLOSSARY.md`, `rust/PORT_MAP.md`
- Dependency research: `rust/research/{platformdirs,macos-automation,liveset-xml,mcp}.md`
- Last replay report: `rust/app-cases/replay-report.md` (generated by replay, not tracked)
- Skill: `rust-anything` (`whole-app.md` + `languages/python.md`)
