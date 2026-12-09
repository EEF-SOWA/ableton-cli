# Handoff — `ableton-cli` Whole-App Rust Port

## Current Status (2026-12-09)
- **Branch / HEAD:** `main` (Waves 0–7 landed; `rust/app/Cargo.toml` dependencies unchanged: `audio-analysis-rs`, `clap`, `flate2`, `quick-xml`, `serde`, `serde_json`, `toml`; added `[[bin]] name = "ableton-cli-mcp"`).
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
- **Verified Checks on Wave 5 + 7:**
  - `cd rust/app && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cargo build --bins`: **155/155** (`ableton-cli`) + **15/15** (`ableton-cli-mcp`) unit tests passed, **0** clippy warnings, both binaries built cleanly. After the 2026-12-09 fixes: `cargo test --bins` **175/175**.
  - Python gate after the same fixes: `uv run python -m ableton_cli.dev_checks` **1983 passed**, `ruff check` / `ruff format --check` clean.
  - Review fixes: MCP input-schema validation (0/12,191 mismatches vs Python `jsonschema` 4.26), concurrent MCP requests, Ctrl-C cleanup for `session capture*` (exit 130, temporary track deleted, clip and transport stopped) and exit 0 for `session watch|events` (same RPC sequence as Python against a fake Remote Script), CPython `shuffle`/float `//` parity, Python float repr in JSON output.
  - `song build` idempotency is no longer a known gap: a rerun of the same spec reports `in_sync: true` with zero steps, and an occupied slot is reconciled instead of failing with "Clip slot already has a clip". `clip_loop_set` is now part of a plan when an existing clip's length differs.
  - Python side of the same fixes (`src/ableton_cli/{song_build.py,commands/song.py,capture.py,client/transport.py}`): real client method names, `track_ref` batch args, idempotent planning, transport stop on interrupt, and a `KeyboardInterrupt`-safe transport read that reconnects instead of desynchronizing the stream.
  - Mock TCP & stdio differential checks: **15 CLI + 1 native `song build` + 4 MCP JSON-RPC** combined checks on `main` (**0** mismatches), plus subagent isolated diff suites (**98/98** `clip_theory` + **15/15** recorded, **52/52** `session_live`, **12/12 + 13/13 + 17/17** `song_build`/`mix_audit`, **19/19** `mcp`).
  - Full replay (`./rust/safe-env.sh rust-anything app replay . --build "$PWD/rust/app/target/debug/ableton-cli"`): **808/810 passed** on 2026-12-09, fallback rate **38.8%** (`314/810`, **496 native cases**). Both failures are `example-105-install-completion` / `example-106-show-completion`, which fall back to the Python CLI and need `ps` for click's shell detection — the sandbox blocks `ps` (`PermissionError: [Errno 1]`), so they are environment artifacts, not regressions. `example-210-screenshot` now passes because a Live window is on screen. Last clean run before this session: 809/810 with only `example-210` failing.
- **Live verification against Ableton Live 12 Suite (2026-12-09, scratch Untitled set, Remote Script 0.6.0, protocol 3):**
  - Read paths byte-identical between Rust and Python: `doctor` 11/11 PASS, `tracks list`, `song info`, `session snapshot`, `mixer audit`; `wait-ready` differs only in `elapsed_ms`.
  - Writes on the scratch set: `clip notes add --pattern` (identical note arrays), `clip notes arpeggiate --mode random --seed` on a 4-note chord (seed 42 reproducible, seed 7 differs, Rust == Python), `song build --plan` (identical plans) and apply (11 steps), rerun reports `in_sync: true` with zero steps.
  - `session capture-direct` interrupted with SIGINT at 2/4/6/8 s: exit 130, temporary track deleted, transport stopped, in both binaries.
  - MCP: `initialize` (protocolVersion 2025-11-25), `tools/list` (296 tools), `tools/call tracks_list` against real Live.
  - GUI state matched the CLI state (`screencapture`; the `agent-desktop` MCP was not loaded this session).

---

## Ordered Next-Agent Checklist

### 1. Wave 8 — `rust-anything app lift` & Cutover
- Implement native root `--help`, subcommand `--help`, `--install-completion`/`--show-completion`, and Click-parity usage error formatting so `fallback` drops from 38.8% to **0%** and `original.rs` / Python CLI dependency can be removed via `rust-anything app lift`.
- Decide with user on intentional exit-99 exception parity (`song undo-step` in `example-253/254-song`, `clip {chords,melody} set --mode replace` in `example-368/369-clip`, `example-196/198-live-set`) and `example-210-screenshot`.
- Clean up `shortcut:` items in `rust/app/src/remote.rs` (Python float formatting below `1e-4` in `sample_meter` and stderr traceback handling if desired).

### 2. Housekeeping & Human Verification Required
- **Worktree cleanup (ASK USER FIRST — destructive git action):**
  - 15 integrated subagent worktrees remain under `agent worktrees/` and 3 empty/stub Codex worktrees remain under `~/.codex/worktrees/{wave3-liveset,wave4-audio,wave6-gui}/ableton-cli`.
- **Manual E2E tests that need Ableton Live open (status per item):**
  - Wave 2 / Wave 5 / Wave 7 live RPC & MCP verification: **done 2026-12-09** for read paths, `song build`, seeded theory transforms, capture interrupt, and the MCP handshake/tool calls (see "Live verification" above). Still unverified against a real set: destructive commands (`tracks delete`, `clip delete`), routing changes, export, save, and `song new`.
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
