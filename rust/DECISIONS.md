# Architectural Decision Records — ableton-cli Rust Port

## ADR-001: Keep Remote Script in Python, Bundle as Static Assets
Status: accepted (2026-12-09)
Context: `remote_script/AbletonCliRemote/` (13,311 LOC) executes inside Ableton Live's embedded Python 3.11 host environment (`import Live`). Live discovers and loads MIDI Remote Scripts as Python packages under `User Library/Remote Scripts/AbletonCliRemote`.
Decision: Keep `remote_script/AbletonCliRemote/` in Python 3.11. Embed its files (along with `skills/ableton-cli/` and `docs/shortcuts.md`) into the Rust binary (e.g., via `include_dir` or build-script manifest) so `install-remote-script`, `install-skill`, and `shortcuts` work from a standalone binary with zero Python runtime dependency.
Consequences: `remote_script/` is out of scope for Rust porting. `ableton-cli` requires zero Python/uv runtime to run, while Live's own embedded Python continues to execute the Remote Script.

## ADR-002: Port CLI and MCP Entry Points; Keep Dev/CI Tooling in Python
Status: accepted (2026-12-09)
Context: `pyproject.toml` defines two user-facing entry points (`ableton-cli` and optional `ableton-cli-mcp`) alongside internal dev/CI tools (`tools/`, `dev_checks.py`, `dev_checks_enforce.py`, `quality_harness/`, `contract_checks.py`, `ci_summary.py`).
Decision: Port `ableton-cli` first (Phase 1) and `ableton-cli-mcp` second (Phase 2) into the standalone Rust app (`rust/app`). Keep `tools/` and `dev_checks`/`quality_harness` as Python dev scripts.
Consequences: Users and agents get standalone native binaries with instant startup; repo CI/snapshot maintenance scripts do not bloat the migration.

## ADR-003: Exclude Dynamic Python Plugin Loading in Phase 1
Status: accepted (2026-12-09)
Context: `src/ableton_cli/plugins/` loads external Python packages via `importlib.metadata.entry_points(group="ableton_cli.plugins")`. A standalone Rust binary has no embedded Python interpreter, and `doctor` currently reports 0 installed plugins.
Decision: Exclude dynamic Python `entry_points` plugin loading in Phase 1. Preserve the `plugins list` / `doctor` plugins JSON shape (returning empty loaded/failed/out_of_sync lists) so contracts stay valid. Revisit an out-of-process plugin protocol only if needed later.
Consequences: Eliminates `importlib.metadata` and `uv` environment inspection dependencies from the Rust binary.

## ADR-004: Equivalence Bar and Contract Compatibility
Status: accepted (2026-12-09)
Context: `ableton-cli` exposes a strict machine contract (`--output json` envelope `{ok, command, args, result, error}`, fixed `ExitCode` values `0, 2, 3, 10, 11, 12, 13, 20, 99`, `ErrorCode` strings, and TCP JSONL protocol v3) alongside human-readable CLI text (`--help`, Rich tables) and numeric audio/XML calculations.
Decision: Match `--output json` envelopes, exit codes, error codes, config files (`config.toml`), `ABLETON_CLI_*` env vars, and TCP JSONL v3 wire format strictly. Allow normalized comparison for human-facing text wrapping/table borders and float comparisons within `--float-tolerance 1e-9`.
Consequences: Automation and agent callers experience drop-in compatibility; `clap` help formatting differences do not block migration.

## ADR-005: Target Platform, Edition, and Cutover Strategy
Status: accepted (2026-12-09)
Context: Primary user environment is macOS Apple Silicon (`aarch64-apple-darwin`), with x86_64 macOS compatibility desirable. Existing `rust/audio-analysis-rs` uses Rust edition `2024`.
Decision: Target `aarch64-apple-darwin` first (portable Rust with `#[cfg(target_os = "macos")]` guards for macOS GUI/CoreGraphics helpers, compatible with `x86_64-apple-darwin`). Use Rust edition `2024` and keep the original Python `ableton-cli` alongside `rust/app` until `app lift` passes 100% replay with 0% fallback. Stop for user review at each wave checkpoint.
Consequences: Safe incremental cutover with `RUST_ANYTHING_UNIT_CORE=original` kill switch for ported `rust/app` routes (per ADR-009), while standalone unit crates such as `rust/audio-analysis-rs` retain per-unit kill switches (`RUST_ANYTHING_UNIT_<NAME>=original`).

## ADR-006: Dependency Replacements
Status: accepted (2026-12-09)
Context: `ableton-cli` runtime depends on `typer`, `click`, `platformdirs`, stdlib (`xml.etree.ElementTree`, `gzip`, `tomllib`, `socket`, `wave`, `subprocess`), macOS `ctypes` (`CoreGraphics`, `CoreFoundation`, `ApplicationServices`), and optional `mcp`.
Decision:
- `typer` / `click` -> `clap` (derive + builder where needed)
- `platformdirs` -> exact `platformdirs`-compatible config path helper (see `rust/research/platformdirs.md`)
- `tomllib` -> `toml` + `serde`
- `gzip` + `xml.etree.ElementTree` -> `flate2` + `quick-xml` / DOM helper (see `rust/research/liveset-xml.md`)
- macOS `osascript` / `screencapture` -> `std::process::Command`; `CoreGraphics`/`ApplicationServices` -> isolated `extern "C"` FFI with `// SAFETY:` comments (see `rust/research/macos-automation.md`)
- `audio_analysis` -> reuse existing gated `rust/audio-analysis-rs` crate directly
- `mcp` (Phase 2) -> JSON-RPC 2.0 over stdio or `rmcp` (see `rust/research/mcp.md`)
Consequences: Zero Python runtime dependencies in the final binary; external OS binaries (`ffmpeg`, `ffprobe`, `osascript`, `screencapture`) remain explicit runtime prerequisites matching original behavior.

## ADR-007: Whole-App Recording Safety Against Running Ableton Live
Status: accepted (2026-12-09)
Context: Ableton Live may be running locally on the user's configured port (e.g. `127.0.0.1:8766`). Scraping `README.md` commands blindly during `app record` would execute destructive commands (`install-remote-script --yes --restart-live`, `transport play`, `tempo set 128`) against the user's live session and real `$HOME`.
Decision: Record `rust/app-cases/` using `--sandbox` and an isolated curated input suite (`rust/app-inputs.jsonl`) with `--name ableton-cli-recorded`, explicit `--config` / isolated `ABLETON_CLI_PORT=19999` / `ABLETON_CLI_TIMEOUT_MS=200` for unreachable-Live cases, and fixture files for offline commands (`config`, `shortcuts`, `set`, `audio`, `remix`). Never hit the user's running Ableton Live instance or `$HOME` during `app record` / `app replay`.
Consequences: Recordings are 100% deterministic, repeatable, and safe to run while Ableton Live is open.

## ADR-008: Static Subcommand Dispatch Replaces Dynamic Imports
Status: accepted (2026-12-09)
Context: `rust-anything analyze` flagged `src/ableton_cli/` and `src/ableton_cli/audio_analysis/` as `blocked` due to `importlib.import_module` in `app_factory.py:117` (lazy subcommand loading) and `transient.py:380` (loading `audio_analysis_rs`).
Decision: Replace dynamic subcommand module imports with static Rust command dispatch (`runtime::run` + command modules ahead of the `clap` front door until Wave 8 cutover) in `rust/app`, and call `audio_analysis_rs::port` directly as a Rust library dependency.
Consequences: Both `blocked` flags are resolved cleanly with zero dynamic code loading.

## ADR-009: Wave 1 Core Runtime Lives In `rust/app`; Unmodeled Input Falls Back
Status: accepted (2026-12-09)
Context: `analyze` marks `src/ableton_cli/` (errors, output, config, shortcuts, runtime) as one `blocked` unit, so there is no bridgeable unit crate or `port.rs` for `app wire` to attach. `units/mod.rs` is rewritten by every `app wire`.
Decision: Port the CLI core (`errors`, `output`, `config`, `shortcuts`, `runtime`, `commands`) and wave command modules directly into `rust/app` (`src/`) and call `runtime::run` from `main.rs` before the clap front door. `runtime::run` handles an argv only when the original's parser would accept it and every value stays inside what the port models. Unmodeled inputs (`--help`, Click usage/trap errors, deferred Wave 4/5/7 subcommands, non-ASCII or oversized integers, floats/tables/dates in TOML config files, and edge values such as `NaN`/malformed JSON error messages) return `None` or `Stop::Fallback` so the original answers. `RUST_ANYTHING_UNIT_CORE=original` sends every ported route back to the original.
Consequences: `app wire` is not used for Wave 1. The original stays the oracle for each declined case, so parity holds by construction there. The ported set grows by removing a decline once the code behind it is ported.

## ADR-010: `song build` Reconciles Existing State Instead of Re-Applying
Status: accepted (2026-12-09)
Context: the compiler emitted `create_clip` for every clip in the spec and `song_scale_set` whenever a key was present, without comparing the session. A second apply therefore failed with "Clip slot already has a clip" and `in_sync` was permanently false for any spec with `key` or `clips`. The `set_track_name` step also sent `{"track": idx}` while the remote handler requires a `track_ref` object, so every apply with a new track died with `BATCH_STEP_FAILED` (the Rust port had copied the same bug).
Decision: `song build` reads the session before compiling (`session_snapshot` for scale payload, track/scene lists and occupied clip slots, `clip_props_get` + `get_clip_notes` per occupied target) and compares:
- scale: `root_note` plus whichever of `scale_name`/`scale_mode` the spec sets;
- clip length: emit `clip_loop_set` when it differs, then rewrite the notes;
- clip notes: exact pitch/velocity/mute/release_velocity and 1e-4 tolerance on start_time/duration/probability/velocity_deviation, ignoring `note_id`;
- notes whose `start_time` is at or past the clip length are rejected as a `SongBuildError` instead of being silently hidden outside the loop;
- a target slot holding a non-MIDI clip fails explicitly.
`set_track_name` now sends `{"track_ref": {"mode": "index", "index": n}, "name": ...}`.
Consequences: reruns report `in_sync: true` with zero steps and never touch Live; `--plan` output changes (track_ref args, `clip_loop_set` steps, empty plans when in sync), which is a deliberate contract change from the broken behaviour. Recorded case `example-258-song` only exercises the missing-spec path and is unaffected.

## ADR-011: Interrupted Captures Stop Playback and Exit 130
Status: accepted (2026-12-09)
Context: `session capture*` starts the transport, moves the playhead and fires the target slot before waiting. On Ctrl-C the wait was abandoned, so Live kept playing the clip the command had just fired; the Python client also read a partial response and the cleanup calls then failed with `PROTOCOL_REQUEST_ID_MISMATCH` (exit 13 instead of 130).
Decision: both implementations clean up on the interrupt path — stop the clip, then the transport — and ignore cleanup errors so the interrupt still reaches the top level as exit 130. Python guards everything after `transport_play` (an interrupt can land before the clip is fired) and its transport closes the connection and reconnects when a read is interrupted. `stop_clip` failures such as "No clip in slot" are tolerated because a queued launch may not have created the clip yet.
Consequences: an interrupted capture leaves the temporary track deleted, the transport stopped and exit code 130, identical in Rust and Python. Verified live at 2/4/6/8 s interrupt points.

## ADR-012: Fix Exit-99 Bugs and Structure `live-set` `OSError`s Before Wave 8 Lift
Status: accepted (2026-12-09)
Context: Six recorded cases (`example-196/198-live-set`, `example-253/254-song`, `example-368/369-clip`) exited with `99` (`INTERNAL_ERROR` + Python traceback): `song undo-step` omitted `method_kwargs={"action": action}`, `clip {chords,melody} set --mode replace` omitted 3 required arguments to `replace_clip_notes`, and `live_set.{save_set,restart_set}` let `osascript` `OSError` propagate uncaught instead of raising a structured `AppError` (unlike `live_menu.py`).
Decision: Fix both Python bugs (`commands/song.py`, `commands/clip/_composition_commands.py`), wrap `osascript` `OSError` in `live_set.py` as structured `INTERNAL_ERROR` (`ExitCode.EXECUTION_FAILED`, 20), mirror the fixes in `rust/app` (`song_cmds.rs`, `clip_theory/cmds.rs`, `gui/live_set.rs`), and re-record only those 6 cases in `rust/app-cases/`.
Consequences: Zero intentional exit-99 traceback parity exceptions remain; both Python and Rust behave identically and cleanly.

## ADR-013: Remove Host-Screen-Dependent `example-210-screenshot` Case
Status: accepted (2026-12-09)
Context: `example-210-screenshot` (`screenshot --window Live --path /tmp/live-window.png`) queries `CGWindowListCopyWindowInfo` for an on-screen window named `Live`. It passes when Ableton Live is open on the host desktop and fails with `INVALID_ARGUMENT` when it is not, making `app replay` and `cargo test` non-deterministic across machines/sessions.
Decision: Remove `example-210-screenshot` from `rust/app-cases/` (`rust-anything.json` drops from 810 to 809 cases). Keep the 4 deterministic screenshot cases (`example-208`, `209`, `211`, `212`).
Consequences: `rust/app-cases/` is 100% deterministic regardless of whether Ableton Live's GUI window is open on screen.

## ADR-014: Direct Pure-Rust Lift of `rust/app` (Follow-up to ADR-009)
Status: accepted (2026-12-09)
Context: After Wave 8 reached 809/809 `app replay` pass with 0.0% fallback (`0/809`), `rust-anything app lift .` refused because `ADR-009` ported Waves 1–7 directly inside `rust/app/src/` (leaving `"units": []` in `rust/app/rust-anything.json`) and customized `main.rs` around `runtime::run`.
Decision: Execute the `whole-app.md` §6 lift checklist directly on `rust/app/`: remove `original.rs`, `cli.rs`, `units/mod.rs`, and `RUST_ANYTHING_UNIT_CORE`; link `audio-analysis-rs` with `default-features = false` (pure Rust, zero Python); add `rust/app/tests/app_cases.rs` running all 809 `rust/app-cases/` cases under `cargo test` with full `safe-env` isolation (`/tmp/ableton-cli-isolated-home`, `ABLETON_CLI_PORT=19999`, `ABLETON_CLI_TIMEOUT_MS=150`, `rust/isolated-bin` on `PATH`); and verify both `cargo test` and `app replay` on the lifted binary.
Consequences: `ableton-cli` and `ableton-cli-mcp` are standalone pure-Rust binaries with zero Python runtime dependency; `cargo test` enforces all 180 unit tests + all 809 recorded CLI cases.

## ADR-014: Direct Standalone Pure-Rust Lift for `rust/app`
Status: accepted (2026-12-09)
Context: `rust-anything app lift` expects units wired in `units/mod.rs` via `app wire` and an unmodified `main.rs` front door. Per ADR-008 and ADR-009, Waves 1–8 ported the entire CLI directly inside `rust/app/src/` and linked `audio-analysis-rs` as a Cargo library dependency instead of generating `app wire` shims, reaching 809/809 passing cases at 0.0% fallback.
Decision: Lift `rust/app` to a standalone pure-Rust binary directly by removing `src/original.rs`, `src/cli.rs`, `src/units/`, `mod original`/`cli`/`units` in `main.rs`, and the `RUST_ANYTHING_UNIT_CORE` kill switch in `runtime.rs`, while retaining `clap` for `ableton-cli-mcp`.
Consequences: `ableton-cli` and `ableton-cli-mcp` compile and run as standalone Rust binaries with zero fallback to the Python CLI.

## ADR-015: Remove the Python CLI
Status: accepted (2026-12-24), supersedes the "keep Python as reference" part of ADR-002
Context: The Rust binaries have replaced the Python CLI since ADR-014, and keeping both meant fixing every bug twice.
Decision: Delete `src/ableton_cli/` with its tests, generators and quality harness. Keep only the Python Remote Script and its tests. Move the command surface snapshot and the group track template into `rust/app/assets/`, and drop the PyO3 bridge from `rust/audio-analysis-rs`.
Consequences: Dynamic Python plugins (ADR-003) are not supported at all. `rust/app-cases/` can no longer be re-recorded from Python, so it is the contract oracle.
