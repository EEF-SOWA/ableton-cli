# Port map: ableton-cli

1 of 66 units have a Rust port; no original changed since it was recorded.

## Ports

| Unit | Crate | In Rust | Kept in the original | Cases | Last diff | Original | Last change |
| --- | --- | --- | --- | ---: | ---: | --- | --- |
| `src/ableton_cli/audio_analysis/` | `rust/audio-analysis-rs` | `onset_candidates` | `extract_groove`, `GrooveSlot`, `GrooveProfile`, `audio_error`, `require_existing_audio_path`, `wav_duration_sec`, `read_wav`, `AudioData`, `analyze_transients`, `TransientAnalysisConfig` | 432 | 432/432 | unchanged | 2026-12-08: switched off |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| `src/ableton_cli/commands/_track_facets.py` | ready | 217 | 4 | 100 |
| `src/ableton_cli/commands/_remix_generate_commands.py` | ready | 229 | 2 | 100 |
| `src/ableton_cli/plugin_api/` | ready | 188 | 4 | 91 |
| `src/ableton_cli/commands/_device_family.py` | ready | 365 | 5 | 89 |
| `tools/` | ready | 795 | 16 | 62 |
| `src/ableton_cli/commands/audio.py` | ready | 175 | 11 | 93 |
| `src/ableton_cli/commands/remix.py` | ready | 522 | 27 | 84 |
| `src/ableton_cli/commands/_arrangement_shared.py` | ready | 34 | 3 | 93 |
| `src/ableton_cli/commands/scenes.py` | caution | 256 | 16 | 99 |
| `src/ableton_cli/commands/_audio_groove_commands.py` | caution | 63 | 2 | 100 |
| `src/ableton_cli/commands/master.py` | caution | 212 | 9 | 100 |
| `src/ableton_cli/commands/mixer.py` | caution | 144 | 8 | 100 |
| `src/ableton_cli/commands/live_menu.py` | caution | 186 | 10 | 100 |
| `src/ableton_cli/commands/live_set.py` | caution | 107 | 4 | 100 |
| `src/ableton_cli/commands/lom.py` | caution | 369 | 25 | 97 |
| `src/ableton_cli/commands/return_track.py` | caution | 175 | 10 | 100 |
| `src/ableton_cli/commands/song.py` | caution | 266 | 14 | 100 |
| `src/ableton_cli/commands/tracks.py` | caution | 131 | 7 | 100 |
| `src/ableton_cli/commands/transport.py` | caution | 263 | 15 | 98 |
| `src/ableton_cli/commands/return_tracks.py` | caution | 74 | 6 | 100 |
| `src/ableton_cli/commands/arrangement.py` | caution | 67 | 2 | 100 |
| `src/ableton_cli/commands/session.py` | caution | 449 | 13 | 92 |
| `src/ableton_cli/commands/track.py` | caution | 311 | 10 | 93 |
| `src/ableton_cli/commands/browser.py` | caution | 431 | 12 | 87 |
| `src/ableton_cli/commands/_client_command_runner.py` | caution | 62 | 4 | 88 |
| `src/ableton_cli/commands/__init__.py` | ready | 1 | 0 | 100 |
| `src/ableton_cli/commands/device.py` | caution | 1003 | 13 | 75 |
| `src/ableton_cli/commands/plugins.py` | caution | 124 | 7 | 95 |
| `src/ableton_cli/commands/shortcuts.py` | caution | 37 | 1 | 98 |
| `remote_script/` | ready | 1 | 0 | 100 |
| `scripts/` | ready | 1 | 0 | 100 |
| `src/ableton_cli/commands/_track_send_commands.py` | caution | 74 | 1 | 97 |
| `src/ableton_cli/commands/_arrangement_locator_commands.py` | caution | 60 | 1 | 97 |
| `src/ableton_cli/commands/_track_routing_commands.py` | caution | 121 | 1 | 92 |
| `src/ableton_cli/commands/plugin_window.py` | caution | 55 | 3 | 99 |
| `src/ableton_cli/commands/_arrangement_clip_commands.py` | caution | 246 | 1 | 88 |
| `src/ableton_cli/commands/_arrangement_session_commands.py` | caution | 42 | 1 | 97 |
| `src/ableton_cli/commands/batch.py` | caution | 756 | 3 | 62 |
| `src/ableton_cli/commands/_arrangement_notes_commands.py` | caution | 250 | 1 | 86 |
| `src/ableton_cli/commands/_arrangement_record_commands.py` | caution | 31 | 1 | 98 |
| `src/ableton_cli/commands/effect.py` | caution | 35 | 1 | 98 |
| `src/ableton_cli/commands/screenshot.py` | caution | 32 | 1 | 98 |
| `src/ableton_cli/liveset/` | caution | 693 | 28 | 47 |
| `src/ableton_cli/commands/_arrangement_clip_props_commands.py` | caution | 238 | 1 | 85 |
| `src/ableton_cli/commands/_audio_transient_commands.py` | caution | 23 | 2 | 98 |
| `src/ableton_cli/commands/_meter_commands.py` | caution | 36 | 1 | 95 |
| `src/ableton_cli/commands/_validation.py` | caution | 482 | 28 | 46 |
| `src/ableton_cli/commands/live_dialog.py` | caution | 19 | 3 | 100 |
| `src/ableton_cli/commands/synth.py` | caution | 25 | 1 | 98 |
| `src/ableton_cli/commands/_track_specs.py` | caution | 14 | 2 | 97 |
| `src/ableton_cli/commands/liveset.py` | caution | 523 | 12 | 79 |
| `src/ableton_cli/mcp_server/` | caution | 886 | 13 | 46 |
| `src/ableton_cli/commands/_track_shared.py` | ready | 12 | 0 | 92 |
| `src/ableton_cli/liveset/ops/` | caution | 958 | 7 | 35 |
| `src/ableton_cli/commands/_params.py` | ready | 25 | 0 | 86 |
| `src/ableton_cli/commands/_arrangement_specs.py` | ready | 3 | 0 | 89 |
| `src/ableton_cli/plugins/` | caution | 1009 | 35 | 37 |
| `src/ableton_cli/contracts/` | caution | 1805 | 7 | 40 |
| `src/ableton_cli/remix/` | caution | 1441 | 47 | 34 |
| `src/ableton_cli/quality_harness/` | caution | 1688 | 42 | 11 |
| `src/ableton_cli/client/` | caution | 2007 | 17 | 16 |
| `remote_script/AbletonCliRemote/live_backend_parts/` | caution | 8619 | 45 | 0 |
| `src/ableton_cli/` | blocked | 10111 | 223 | 0 |
| `remote_script/AbletonCliRemote/` | caution | 4692 | 33 | 0 |
| `src/ableton_cli/commands/clip/` | caution | 3373 | 72 | 0 |

1 of these unit has no port on purpose (1 blocked, 0 kept in the original), so 64 units are left to port:

- `src/ableton_cli/`: blocked, Uses dynamic code (eval, code built at runtime or computed imports)

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
