# Whole-App Rust Port Map — `ableton-cli`

## Goal
Rewrite the `ableton-cli` CLI (and Phase 2 `ableton-cli-mcp`) into a standalone pure Rust binary (`rust/app`) with zero Python/uv runtime dependencies, keeping `remote_script/AbletonCliRemote/` in Python (bundled as static assets) and keeping the original Python code as reference until cutover.

## ADR Index (`rust/DECISIONS.md`)
- **ADR-001**: Keep `remote_script/` in Python; bundle as static assets
- **ADR-002**: Port `ableton-cli` (Phase 1) + `ableton-cli-mcp` (Phase 2); keep `tools/` & `quality_harness/` in Python
- **ADR-003**: Exclude dynamic Python plugin loading in Phase 1
- **ADR-004**: Strict JSON/exit-code/TCP v3 contract; normalized text & `1e-9` float tolerance
- **ADR-005**: macOS `aarch64` primary (`x86_64` compatible), Rust edition 2024, wave checkpoints
- **ADR-006**: Dependency replacements (`clap`, `toml`, `flate2`, `quick-xml`, `std::process::Command`, `audio-analysis-rs`)
- **ADR-007**: Safe offline/isolated recording (`--sandbox`, no live Ableton mutation)
- **ADR-008**: Static `clap` dispatch + direct Rust crate calls resolve `blocked` dynamic imports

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
| 2 | TCP JSONL v3 client: `src/ableton_cli/client/` + `capabilities` + `installer` + `doctor` + `plugins` (`ping`, `wait-ready`, `doctor`, `install-*`, `completion`, `plugins list/sync/info`) | ~4,500 | `done` (2026-12-09) | `TcpJsonlTransport`/`RecordingTransport`/`ReplayTransport`, SHA-256 `command_set_hash`, static `remote_script/` + `SKILL.md` embedding (`build.rs`), `doctor` (11 checks + macOS dialog check), `install-remote-script` (live restart awaits Wave 6), `install-skill`, `plugins list/sync/info` (ADR-003). Verified 35 unit tests, clippy `-D warnings`, 24+ mock TCP/installer/doctor differential checks (0 mismatches), full replay 809/810, fallback 95.1% (770/810) |
| 3 | Offline `.als` engine: `src/ableton_cli/liveset/` + `liveset/ops/` + `commands/liveset.py` | ~2,174 | `open` | Gzip + XML DOM (`inspect`, `lint`, `diff`, `tempo`, `automation`, `follow-actions`, `clip replace-audio`) |
| 4 | Audio analysis + Remix engine: `src/ableton_cli/audio_analysis/` (full) + `src/ableton_cli/remix/` + `commands/audio.py`, `commands/remix.py` | ~2,600 | `open` | Reuses `audio-analysis-rs`, calls `ffmpeg`/`ffprobe` subprocess where required |
| 5 | Remote command groups (`transport`, `song`, `tracks`, `track`, `clip`, `arrangement`, `device`, `effect`, `synth`, `mixer`, `master`, `scenes`, `session`, `browser`, `return_track*`, `lom`, `batch`) | ~7,000 | `in progress` (2026-12-09) | Done: `transport`, `song` (excl. `build`/`undo-step`), `tracks`, `track`, `mixer` (excl. `audit`), `master`, `scenes`, `session` (`info`, `snapshot`, `stop-all-clips`, `diff`), `browser` (all 10 commands), `return-tracks`, `return-track`, `effect`, `synth`, `lom`, `arrange`, `clip-edit`, `rack`, `view`, `record` (`rust/app/src/{remote,refs,transport_cmds,song_cmds,tracks_cmds,track_cmds,mixer_cmds,master_cmds,scenes_cmds,session_cmds,browser_cmds,return_tracks_cmds,device_family_cmds,lom_cmds}.rs`). Verified: 55 cargo unit tests, clippy `-D warnings`, 254+89 mock TCP differential checks (0 mismatches), full replay **809/810**, fallback **69.5% (563/810, 247 native cases)**. Remaining: `clip`, `arrangement`, `device`, `batch` (plus `song build`, `song undo-step`, `mixer audit`, `session capture*/watch/events`). |
| 6 | macOS GUI automation (`live_dialog`, `live_menu`, `live_set`, `live_restart`, `plugin_window`, `screenshot`) | ~1,400 | `open` | `osascript`, `screencapture`, isolated CoreGraphics FFI |
| 7 | Phase 2: `src/ableton_cli/mcp_server/` (`ableton-cli-mcp`) | ~886 | `open` | Optional MCP stdio server binary |
| 8 | Lift (`rust-anything app lift`) & Cutover | — | `open` | 0% fallback, pure Rust binary, `cargo test` runs `app-cases` |

## Out of Scope (Kept in Python)
- `remote_script/` and `remote_script/AbletonCliRemote/` (runs inside Ableton Live Python 3.11)
- `tools/`, `scripts/`, `src/ableton_cli/quality_harness/`, `dev_checks*.py`, `contract_checks.py`, `ci_summary.py`
- `src/ableton_cli/plugin_api/` and dynamic Python plugin loading in `src/ableton_cli/plugins/` (ADR-003)

## Open Questions
- `example-210-screenshot` recorded a Live window on screen and now fails on the original too (`no on-screen window matches 'Live'`). Replay is 809/810 until Live shows a window again. Decide whether the case should stay in the suite.
