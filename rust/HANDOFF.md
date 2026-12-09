# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Branch / HEAD:** `main` (Waves 0–8 landed — standalone pure-Rust `ableton-cli` and `ableton-cli-mcp`; `rust/app/Cargo.toml` dependencies unchanged: `audio-analysis-rs`, `clap`, `flate2`, `quick-xml`, `serde`, `serde_json`, `toml`; added `[[bin]] name = "ableton-cli-mcp"`).
- **Completed Waves:**
  - **Wave 0 (`rust/audio-analysis-rs`):** `onset_candidates` gated (18/18 gate, 432/432 cases).
  - **Wave 1 (Core Runtime):** `errors` (9 `ExitCode`s), `output`, `config`, `shortcuts`, `compact`, `device_profiles`, `command_registry` (358 descriptors + 7 aliases), `--plan`/`--dry-run`/`--require-confirmation`, `--log-file`.
  - **Wave 2 (TCP & Installers):** `TcpJsonlTransport` / `RecordingTransport` / `ReplayTransport`, `capabilities`, `build.rs` static embedding (`remote_script/AbletonCliRemote/` + `SKILL.md`), `platform_paths`, `doctor` (11 checks + macOS dialog check), `installer`, `plugins` (`list|sync|info`, ADR-003), `ping`, `wait-ready`, `completion`.
  - **Wave 3 (`set` / `.als`):** `rust/app/src/{liveset/,liveset_cmds.rs}` — all 11 subcommands (`inspect`, `lint`, `diff`, `plugins list` via `/usr/bin/sqlite3`, `automation write|shape`, `tempo set`, `locators replace`, `group create`, `clip replace-audio`, `follow-action`).
  - **Wave 4 (`audio`, `remix`, `clip cut-to-drum-rack`):** `rust/app/src/{audio_engine/,remix/,remix_cmds.rs}` linking `rust/audio-analysis-rs` (`pyo3` optional, `4d84637`) — all `audio` (`transient analyze`, `groove extract`, `render`, `asset`, `sections`, `beatgrid`, `analyze`, `stems`), all `remix` (`init`, `inspect`, `set-target`, `plan`, `arrange`, `apply`, `import-assets`, `generate`, `vocal-chop`, `qa`, `export-plan`, `mastering *`, explicit `NOT_IMPLEMENTED` stubs), and `clip cut-to-drum-rack`.
  - **Wave 5 (All 23 RPC groups + deferred theory/SMF/pattern/capture/streaming/`song build`/`mixer audit`):**
    - Core RPC across all 23 groups in `rust/app/src/{remote,refs,notes,*_cmds,clip_cmds/}.rs`.
    - `rust/app/src/clip_theory/` (`mod.rs`, `pattern.rs`, `midi.rs`, `chord_analysis.rs`, `groove_apply.rs`, `cmds.rs`): `--pattern` mini-notation (`clip notes add --pattern`, `arrangement clip create --pattern`), `clip chords set`, `clip melody set`, `clip notes {import-midi, export-midi, groove extract, transpose-in-scale, arpeggiate, euclidean, ratchet, retrograde, apply-groove, analyze}`. (Note: `clip {chords,melody} set --mode replace` run validation/`--plan`/`--dry-run` in Rust then `Stop::Fallback` for Python exit-99 parity with `example-368/369-clip`.)
    - `rust/app/src/session_live/` (`mod.rs`, `events.rs`, `watch.rs`, `capture.rs`, `cmds.rs`): `session {capture, capture-tracks, capture-direct, capture-mix, watch, events}`.
    - `rust/app/src/{song_build.rs, mix_audit.rs}` + `remix/harmony.rs` (`progression_notes_with_rhythm`): `song build` and `mixer audit`. `song build` also repairs the upstream `list_tracks`/`list_scenes` bug (real `tracks_list`/`scenes_list` RPCs), sends `track_ref` in the `set_track_name` step, and is idempotent: it compares the current scale, clip length and clip notes, skips matching work, resizes with `clip_loop_set` when the length differs, and rejects notes that start past the clip length. (`song undo-step` stays on original fallback per `example-253/254-song`.)
  - **Wave 6 (macOS GUI):** `rust/app/src/{gui/,gui_cmds.rs}` — `live-dialog`, `live-menu`, `live-set`, `plugin-window`, `screenshot`, and `install-remote-script --restart-live` (isolated macOS CoreGraphics/CoreFoundation/ApplicationServices FFI + RAII `CFRelease` guards).
  - **Wave 7 (`ableton-cli-mcp`):** `rust/app/src/{mcp/{mod,guide,tools,server}.rs,bin/ableton_cli_mcp.rs}` + `[[bin]] name = "ableton-cli-mcp"` — embeds `tests/snapshots/command_surface_snapshot.json` for all 347 tools (296 default-exposed), stdio JSON-RPC, spawns sibling `ableton-cli` with SIGINT 10s grace.
  - **Wave 8 (Help/Usage Parity & Standalone Lift):** `rust/app/src/cli_surface.rs` (native `--help`, `--install-completion`/`--show-completion`, Click/Rich usage errors), ADR-012 (6 exit-99 fixes in Python + Rust), ADR-013 (`example-210-screenshot` removed -> 809 deterministic cases), ADR-014 (standalone pure-Rust lift removing `original.rs`, `cli.rs`, `units/`, and `RUST_ANYTHING_UNIT_CORE`).
- **Verified Checks on Wave 8:**
  - `cd rust/app && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cargo build --bins`: **181 passed** (3 suites: 165 `ableton-cli` unit + 15 `ableton-cli-mcp` unit + `app_cases_match_pure_rust_binary` running all **809/809** recorded cases), **0** clippy warnings, both binaries built cleanly as standalone Rust.
  - Full replay (`./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"`): **809/809 passed**, **0.0%** fallback (pure Rust standalone binary).
  - Full Python gate: `uv run python -m ableton_cli.dev_checks && uv run ruff check . && uv run ruff format --check .`: **1986 passed**, lint clean, 443 files formatted.
  - Smoke check: `ableton-cli --version` (`0.6.0`), `ableton-cli --help`, `ableton-cli song --help`.
- **Live verification against Ableton Live 12 Suite (2026-12-09, scratch Untitled set, Remote Script 0.6.0, protocol 3):**
  - Read paths byte-identical between Rust and Python: `doctor` 11/11 PASS, `tracks list`, `song info`, `session snapshot`, `mixer audit`; `wait-ready` differs only in `elapsed_ms`.
  - Writes on the scratch set: `clip notes add --pattern` (identical note arrays), `clip notes arpeggiate --mode random --seed` on a 4-note chord (seed 42 reproducible, seed 7 differs, Rust == Python), `song build --plan` (identical plans) and apply (11 steps), rerun reports `in_sync: true` with zero steps.
  - `session capture-direct` interrupted with SIGINT at 2/4/6/8 s: exit 130, temporary track deleted, transport stopped, in both binaries.
  - MCP: `initialize` (protocolVersion 2025-11-25), `tools/list` (296 tools), `tools/call tracks_list` against real Live.
  - GUI state matched the CLI state (`screencapture`; the `agent-desktop` MCP was not loaded this session).

---

## Ordered Next-Agent Checklist

### 1. Cutover & Housekeeping (Complete except optional live/packaging steps)
- **Worktree cleanup:** Done — all 20 integrated wave worktrees (17 subagent + 3 Codex wave worktrees) and their temporary branches were removed (`../ableton-cli-wt-follow-actions` and `../ableton-cli-wt-osa-fallback` preserved).
- **Optional release/cutover:** `cargo build --release --manifest-path rust/app/Cargo.toml --bins` and replacing `~/.local/bin/ableton-cli` / `ableton-cli-mcp` when ready.
- **Manual E2E tests that need Ableton Live open (status per item):**
  - Wave 2 / Wave 5 / Wave 7 live RPC & MCP verification: **done 2026-12-09** for read paths, `song build`, seeded theory transforms, capture interrupt, and the MCP handshake/tool calls (see "Live verification" above). Still unverified against a real set: destructive commands (`tracks delete`, `clip delete`), routing changes, export, save, and `song new`.
  - Wave 3 opening Rust-written `.als` files in Ableton Live to confirm real DAW compatibility beyond `set inspect`/`set lint`.
  - Wave 6 live macOS GUI verification (`osascript`, `screencapture`, `live-dialog` status / `live-menu list File` verified 2026-12-09; `live-set`, `plugin-window`, `install-remote-script --restart-live` still pending).

---

## Critical Safety & Harness Rules
- **NEVER run `rust-anything app record|replay|front-door|wire|lift` directly!** ALWAYS wrap with `./rust/safe-env.sh`:
  ```sh
  ./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"
  ```
  `safe-env.sh` isolates `HOME` (`/tmp/ableton-cli-isolated-home`), forces `ABLETON_CLI_PORT=19999` and `ABLETON_CLI_TIMEOUT_MS=150`, and shadows `osascript`, `screencapture`, `open`, and `agent-desktop` via `rust/isolated-bin/`.
- **Differential harnesses:** Invoke `.venv/bin/ableton-cli` (under `./rust/safe-env.sh`) instead of `uv run ableton-cli` to avoid macOS `CFPropertyListCreateFromXMLData()` stderr warnings polluting stderr comparisons.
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
- Last replay report: `rust/app-cases/replay-report.md`
- Skill: `rust-anything` (`whole-app.md` + `languages/python.md`)
