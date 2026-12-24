# Whole-App Rust Port Map — `ableton-cli`

## Goal
Rewrite the `ableton-cli` CLI (and Phase 2 `ableton-cli-mcp`) into a standalone pure Rust binary (`rust/app`) with zero Python/uv runtime dependencies, keeping `remote_script/AbletonCliRemote/` in Python (bundled as static assets). Cutover is done: the original Python CLI was removed on 2026-12-24 (`git show c2659e8:<path>` reads it).

## ADR Index (`rust/DECISIONS.md`)
- **ADR-001**: Keep `remote_script/` in Python; bundle as static assets
- **ADR-002**: Port `ableton-cli` (Phase 1) + `ableton-cli-mcp` (Phase 2); keep `tools/` & `quality_harness/` in Python
- **ADR-003**: Exclude dynamic Python plugin loading in Phase 1
- **ADR-004**: Strict JSON/exit-code/TCP v3 contract; normalized text & `1e-9` float tolerance
- **ADR-005**: macOS `aarch64` primary (`x86_64` compatible), Rust edition 2024, wave checkpoints
- **ADR-006**: Dependency replacements (`clap`, `toml`, `flate2`, `quick-xml`, `std::process::Command`, `audio-analysis-rs`)
- **ADR-007**: Safe offline/isolated recording (`--sandbox`, no live Ableton mutation)
- **ADR-008**: Static dispatch + direct Rust crate calls resolve `blocked` dynamic imports
- **ADR-009**: Core runtime & command modules live in `rust/app` (`runtime::run` before clap); unmodeled input falls back
- **ADR-010**: `song build` reconciles existing state (scale, clip length, clip notes) instead of re-applying
- **ADR-011**: Interrupted captures stop the clip and transport and exit 130
- **ADR-012**: Fix 6 exit-99 bugs (`song undo-step`, `clip {chords,melody} set --mode replace`, `live-set` `OSError`s) in Python + Rust
- **ADR-013**: Remove host-screen-dependent `example-210-screenshot` from `rust/app-cases/` (809 deterministic cases)
- **ADR-014**: Direct standalone pure-Rust lift for `rust/app` (`original.rs`, `cli.rs`, `units/`, `KILL_SWITCH` removed)
- **ADR-015**: Remove the Python CLI; Rust CLI/MCP plus the Python Remote Script only

## Research Topics (`rust/research/`)
- [platformdirs.md](research/platformdirs.md) — `user_config_dir` path exact match on macOS/Linux/Windows
- [macos-automation.md](research/macos-automation.md) — `osascript`, `screencapture`, and `CoreGraphics`/`ApplicationServices` FFI
- [liveset-xml.md](research/liveset-xml.md) — `.als` gzip + XML round-trip semantics
- [mcp.md](research/mcp.md) — `ableton-cli-mcp` JSON-RPC stdio design (Phase 2)

## Foundation Milestones
| Milestone | State | Notes |
|---|---|---|
| Grilling + `DECISIONS.md` / `GLOSSARY.md` / `MAP.md` | `done` (2026-12-09) | Q1–Q5 settled (Option B) |
| Background research (`rust/research/*.md`) | `done` (2026-12-09) | 4 primary-source research docs (`platformdirs`, `macos-automation`, `liveset-xml`, `mcp`) |
| Whole-app recording (`rust/app-cases/`) | `done` (2026-12-09) | 810/810 cases recorded via `./rust/safe-env.sh`, 0 unstable, 0 line/order noise |
| Rust front door (`rust/app`) | `done` (2026-12-09) | `rust/app` built & replayed: **810/810 passed, 100.0% fallback** |
| Wave 1 routes in `rust/app` | `done` (2026-12-09) | Core runtime complete: `errors`, `output`, `config`, `shortcuts`, `compact`, `device_profiles`, `command_registry` (358 descriptors + 7 aliases), `--plan`/`--dry-run`/`--require-confirmation`, `--log-file` (help/usage text stays with original until Wave 8) |
| Wave 2 routes in `rust/app` | `done` (2026-12-09) | TCP JSONL v3 client (`client/` + `capabilities`), static asset bundling (`build.rs` embeds `remote_script/AbletonCliRemote/` & `skills/ableton-cli/SKILL.md`), `platform_paths`, `installer`, `doctor`, `plugins` (ADR-003), serving `ping`, `wait-ready`, `doctor`, `install-remote-script`, `install-skill`, `completion`, `plugins list/sync/info`. Replay **809/810**, fallback **95.1% (770/810, 40 native cases)** (`example-210-screenshot` also fails on the unmodified original: no on-screen Live window on this machine) |

## Porting Waves (In Scope)
| Wave | Unit / Group | LOC (approx) | State | Notes |
|---|---|---|---|---|
| 0 | `src/ableton_cli/audio_analysis/` (`onset_candidates`) | 483 | `done` (`rust/audio-analysis-rs`, gate 18/18, 432/432) | Remaining `transient.py` / `io.py` / `groove.py` wire into `rust/app` in Wave 4 |
| 1 | Core runtime: `errors`, `output`, `config`, `runtime`, `shortcuts`, `compact`, `device_profiles`, `command_registry` | ~2,500 | `done` (2026-12-09) | Full core runtime landed in `rust/app`: all 9 `ExitCode`s, JSON envelope & `--compact`, `config`, `shortcuts`, `device_profiles`, `command_registry`, `--plan`/`--dry-run`/`--require-confirmation`, `--log-file`. Help/usage-error text stays with the original until Wave 8 cutover |
| 2 | TCP JSONL v3 client: `src/ableton_cli/client/` + `capabilities` + `installer` + `doctor` + `plugins` (`ping`, `wait-ready`, `doctor`, `install-*`, `completion`, `plugins list/sync/info`) | ~4,500 | `done` (2026-12-09) | `TcpJsonlTransport`/`RecordingTransport`/`ReplayTransport`, SHA-256 `command_set_hash`, static `remote_script/` + `SKILL.md` embedding (`build.rs`), `doctor` (11 checks + macOS dialog check), `install-remote-script` (`--restart-live` wired in Wave 6), `install-skill`, `plugins list/sync/info` (ADR-003). Verified 35 unit tests, clippy `-D warnings`, 24+ mock TCP/installer/doctor differential checks (0 mismatches), full replay 809/810, fallback 95.1% (770/810) |
| 3 | Offline `.als` engine: `src/ableton_cli/liveset/` + `liveset/ops/` + `commands/liveset.py` | ~2,174 | `done` (2026-12-09) | Ported into `rust/app/src/{liveset/,liveset_cmds.rs}` with `flate2` + `quick-xml` (all 11 `set` subcommands: `inspect`, `lint`, `diff`, `plugins list` via `/usr/bin/sqlite3`, `automation write/shape`, `tempo set`, `locators replace`, `group create`, `clip replace-audio`, `follow-action`) |
| 4 | Audio analysis + Remix engine: `src/ableton_cli/audio_analysis/` (full) + `src/ableton_cli/remix/` + `commands/audio.py`, `commands/remix.py`, `clip cut-to-drum-rack` | ~2,600 | `done` (2026-12-09) | Ported into `rust/app/src/{audio_engine/,remix/,remix_cmds.rs}` linking `audio-analysis-rs` (`pyo3` optional) + `clip cut-to-drum-rack`: all `audio` subcommands (`transient analyze`, `groove extract`, `render`, `asset`, `sections`, `beatgrid`, `analyze`, `stems`) + all `remix` subcommands (`init`, `inspect`, `set-target`, `plan`, `arrange`, `apply`, `import-assets`, `generate drums/bass/chords`, `vocal-chop`, `qa`, `export-plan`, `mastering *`, explicit `NOT_IMPLEMENTED` stubs). Verified: **120** cargo tests, `clippy -D warnings` clean, **26/26** combined + 128 subagent differential cases (0 mismatches), replay **809/810**, fallback **41.9% (339/810, 471 native cases)** |
| 5 | Remote command groups (`transport`, `song`, `tracks`, `track`, `clip`, `arrangement`, `device`, `effect`, `synth`, `mixer`, `master`, `scenes`, `session`, `browser`, `return_track*`, `lom`, `batch`) | ~7,000 | `done` (2026-12-09) | Full Wave 5 coverage landed across all 23 command groups + deferred local/theory/capture/streaming subcommands (`clip_theory/`, `session_live/`, `song_build.rs`, `mix_audit.rs`, `arrangement_cmds.rs`, `clip_cmds/`, `session_cmds.rs`, `song_cmds.rs`, `mixer_cmds.rs`). Only `song undo-step` / `clip {chords,melody} set --mode replace` exit-99 parity and `--help`/usage traps defer to original until Wave 8 |
| 6 | macOS GUI automation (`live_dialog`, `live_menu`, `live_set`, `live_restart`, `plugin_window`, `screenshot`) | ~1,400 | `done` (2026-12-09) | Ported into `rust/app/src/{gui/,gui_cmds.rs}` (`osascript`, `screencapture`, `agent-desktop`, isolated macOS CoreGraphics/CoreFoundation/ApplicationServices FFI with RAII guards) covering `live-dialog`, `live-menu`, `live-set`, `plugin-window`, `screenshot`, and `install-remote-script --restart-live`. Combined Waves 1–3, 5–6 check: **100** cargo tests, `clippy -D warnings` clean, replay **809/810**, fallback **49.1% (398/810, 412 native cases)** |
| 7 | Phase 2: `src/ableton_cli/mcp_server/` (`ableton-cli-mcp`) | ~886 | `done` (2026-12-09) | Ported into `rust/app/src/{mcp/,bin/ableton_cli_mcp.rs}` (`[[bin]] name = "ableton-cli-mcp"` in `Cargo.toml`): embeds `tests/snapshots/command_surface_snapshot.json` for all 347 tools (296 default-exposed), stdio JSON-RPC, spawns sibling `ableton-cli` with SIGINT 10s grace. Combined Wave 5+7 check: **175** cargo tests, `clippy -D warnings` clean, **15 CLI + 1 `song build` + 4 MCP** diff checks (0 mismatches), live verification against Ableton Live 12 (see `HANDOFF.md`), replay **808/810**, fallback **38.8% (314/810, 496 native cases)** — the two failures are `example-105/106-*-completion`, which need `ps` for click shell detection and the sandbox blocks it |
| 8 | Lift (`rust-anything app lift`) & Cutover | — | `done` (2026-12-09) | Native `--help`, `--install-completion`/`--show-completion`, and Click/Rich usage errors in `rust/app/src/cli_surface.rs`, 6 exit-99 fixes (ADR-012), and `example-210-screenshot` removal (ADR-013). Direct standalone lift (ADR-014) removed `original.rs`, `cli.rs`, `units/`, and `KILL_SWITCH` and added `rust/app/tests/app_cases.rs`. Verified **181 passed** (3 suites: 165 `ableton-cli` unit + 15 `ableton-cli-mcp` unit + 809/809 `app_cases`), `clippy -D warnings` clean, **809/809** replay passing (**0.0%** fallback) |

## Out of Scope (Kept in Python)
- `remote_script/` and `remote_script/AbletonCliRemote/` (runs inside Ableton Live Python 3.11)
- `tools/check_remote_script_runtime.py`, `tools/latency_probe.py` and `tests/` (Remote Script checks)

## Not Ported (Removed)
- Python quality harness, `dev_checks*.py`, `contract_checks.py`, `ci_summary.py`, snapshot and skill-doc generators
- `src/ableton_cli/plugin_api/` and dynamic Python plugin loading (ADR-003): not supported by the Rust CLI

## Open Questions
- None (both `example-210-screenshot` and `example-105/106-*-completion` resolved in Wave 8 via ADR-013 and `cli_surface.rs`).
