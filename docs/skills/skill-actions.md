# Skill Actions Reference

Stable action names and CLI mappings for automation wrappers.

| Action | CLI command | Capability |
| --- | --- | --- |
| `ping` | `ableton-cli --output json ping` | Check connectivity and protocol metadata. |
| `wait_ready` | `ableton-cli --output json wait-ready` | Poll until Ableton Live and the Remote Script are reachable. |
| `get_song_info` | `ableton-cli --output json song info` | Read global song state such as tempo and transport status. |
| `song_new` | `ableton-cli --output json song new` | Create a new Ableton Set when supported by Live API. |
| `song_undo` | `ableton-cli --output json song undo` | Undo the most recent Ableton operation when supported by Live API. |
| `song_redo` | `ableton-cli --output json song redo` | Redo the most recently undone Ableton operation when supported by Live API. |
| `song_undo_step` | `ableton-cli --output json song undo-step <begin|end>` | Group the changes made between begin and end into one Live undo step. |
| `song_save` | `ableton-cli --output json song save --path <als>` | Save the current Ableton Set to a target path when supported. |
| `song_export_audio` | `ableton-cli --output json song export audio --path <wav>` | Export session audio to a target path when supported. |
| `get_session_info` | `ableton-cli --output json session info` | Read session view state and structure information. |
| `get_track_info` | `ableton-cli --output json track info --track-index <track>` | Read one track details by selector. |
| `play` | `ableton-cli --output json transport play` | Start transport playback from the current playhead position. |
| `stop` | `ableton-cli --output json transport stop` | Stop transport playback. |
| `set_tempo` | `ableton-cli --output json transport tempo set <bpm>` | Update song tempo in BPM. |
| `transport_position_get` | `ableton-cli --output json transport position get` | Read current transport beat/time position. |
| `transport_position_set` | `ableton-cli --output json transport position set <beats>` | Move transport playhead to a beat position, verified by read-back. |
| `transport_rewind` | `ableton-cli --output json transport rewind` | Rewind transport playhead to beat 0. |
| `arrangement_record_start` | `ableton-cli --output json arrangement record start` | Start arrangement recording when supported by Live API. |
| `arrangement_record_stop` | `ableton-cli --output json arrangement record stop` | Stop arrangement recording when supported by Live API. |
| `locators_list` | `ableton-cli --output json arrangement locator list` | List arrangement locators (cue points) sorted by time. |
| `locator_add` | `ableton-cli --output json arrangement locator add <time> <name>` | Add or rename an arrangement locator at a beat position. |
| `locator_delete` | `ableton-cli --output json arrangement locator delete <index>` | Delete an arrangement locator by index. |
| `list_tracks` | `ableton-cli --output json tracks list` | List all tracks and their basic properties. |
| `create_midi_track` | `ableton-cli --output json tracks create midi [--index <index>]` | Insert a MIDI track at an index or append. |
| `create_audio_track` | `ableton-cli --output json tracks create audio [--index <index>]` | Insert an audio track at an index or append. |
| `tracks_delete` | `ableton-cli --output json tracks delete <track>` | Delete a track by index when supported by Live API. |
| `set_track_name` | `ableton-cli --output json track name set <name> --track-index <track>` | Rename a track. |
| `set_track_volume` | `ableton-cli --output json track volume set <value> --track-index <track>` | Set track volume in range 0.0 to 1.0. |
| `get_track_mute` | `ableton-cli --output json track mute get --track-index <track>` | Read track mute state. |
| `set_track_mute` | `ableton-cli --output json track mute set <value> --track-index <track>` | Update track mute state. |
| `get_track_solo` | `ableton-cli --output json track solo get --track-index <track>` | Read track solo state. |
| `set_track_solo` | `ableton-cli --output json track solo set <value> --track-index <track>` | Update track solo state. |
| `get_track_arm` | `ableton-cli --output json track arm get --track-index <track>` | Read track arm state. |
| `set_track_arm` | `ableton-cli --output json track arm set <value> --track-index <track>` | Update track arm state. |
| `get_track_panning` | `ableton-cli --output json track panning get --track-index <track>` | Read track panning value. |
| `set_track_panning` | `ableton-cli --output json track panning set <value> --track-index <track>` | Update track panning in range -1.0 to 1.0. |
| `get_track_meter` | `ableton-cli --output json track meter get --track-index <track> --samples <n> --interval-ms <ms>` | Read a track's output meter peak and mean over a sampling window. |
| `get_track_send` | `ableton-cli --output json track send get <send> --track-index <track>` | Read one track send level by 0-based send index. |
| `set_track_send` | `ableton-cli --output json track send set <send> <value> --track-index <track>` | Update one track send level in range 0.0 to 1.0. |
| `rename_return_track` | `ableton-cli --output json return-tracks rename <return-track> <name>` | Rename a return track by its 0-based index. |
| `list_return_tracks` | `ableton-cli --output json return-tracks list` | List all return tracks and their mixer state. |
| `set_return_track_volume` | `ableton-cli --output json return-track volume set <return-track> <value>` | Update one return-track volume in range 0.0 to 1.0. |
| `get_master_info` | `ableton-cli --output json master info` | Read master track name, volume, and panning. |
| `get_master_meter` | `ableton-cli --output json master meter get --samples <n> --interval-ms <ms>` | Read the main output meter peak and mean over a sampling window. |
| `list_master_devices` | `ableton-cli --output json master devices list` | List master track devices and parameters. |
| `set_set_tempo` | `ableton-cli --output json set tempo set --path <als> --out <new-als> --bpm <bpm>` | Write the manual tempo of an offline Live Set; refuses when the tempo is automated. |
| `analyze_clip_notes` | `ableton-cli --output json clip notes analyze <track> <clip> [--key <key>] [--window-beats <beats>]` | Read clip notes and report the chord per beat window, with roman numerals when a key is given. |
| `audit_mixer` | `ableton-cli --output json mixer audit [--unity-volume <value>] [--tolerance <value>]` | Audit fader, send, solo and mute state against the unity reference; returns findings and a per-track table. |
| `set_mixer_crossfader` | `ableton-cli --output json mixer crossfader set <value>` | Update mixer crossfader position in range -1.0 to 1.0. |
| `set_mixer_cue_routing` | `ableton-cli --output json mixer cue-routing set <routing>` | Update cue routing using an exact routing name. |
| `get_track_routing_input` | `ableton-cli --output json track routing input get --track-index <track>` | Read current and available input routing for one track. |
| `set_track_routing_output` | `ableton-cli --output json track routing output set --track-index <track> --type <routing-type> [--channel <routing-channel>]` | Update output routing using exact type and channel names. |
| `create_clip` | `ableton-cli --output json clip create <track> <clip> --length <beats>` | Create a clip in a slot with a target beat length. |
| `add_notes_to_clip` | `ableton-cli --output json clip notes add <track> <clip> (--notes-json '<json-array>' | --notes-file <path>)` | Add MIDI notes to an existing clip slot. |
| `get_clip_notes` | `ableton-cli --output json clip notes get <track> <clip> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]` | Read clip notes with optional time/pitch filters. |
| `clear_clip_notes` | `ableton-cli --output json clip notes clear <track> <clip> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]` | Remove matching clip notes by optional time/pitch filters. |
| `replace_clip_notes` | `ableton-cli --output json clip notes replace <track> <clip> (--notes-json '<json-array>' | --notes-file <path>) [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]` | Clear matching notes then add replacement notes. |
| `update_clip_notes` | `ableton-cli --output json clip notes update <track> <clip> (--notes-json '<json-array>' | --notes-file <path>)` | Edit existing notes in place by note_id without disturbing unrelated notes (requires Live 12+ extended note API). |
| `arrangement_clip_notes_add` | `ableton-cli --output json arrangement clip notes add <track> <index> (--notes-json '<json-array>' | --notes-file <path>)` | Add MIDI notes to an arrangement clip by list index. |
| `arrangement_clip_notes_get` | `ableton-cli --output json arrangement clip notes get <track> <index> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]` | Read arrangement clip notes with optional time/pitch filters. |
| `arrangement_clip_notes_clear` | `ableton-cli --output json arrangement clip notes clear <track> <index> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]` | Remove matching arrangement clip notes by optional time/pitch filters. |
| `arrangement_clip_notes_replace` | `ableton-cli --output json arrangement clip notes replace <track> <index> (--notes-json '<json-array>' | --notes-file <path>) [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]` | Clear matching arrangement notes then add replacements. |
| `arrangement_clip_notes_import_browser` | `ableton-cli --output json arrangement clip notes import-browser <track> <index> <target> [--mode <replace|append>] [--import-length] [--import-groove]` | Import notes from a browser `.alc` item into an arrangement clip. |
| `arrangement_clip_delete` | `ableton-cli --output json arrangement clip delete <track> [index] [--start <beat> --end <beat>] [--all]` | Delete arrangement clips by index, time range, or all mode. |
| `arrangement_from_session` | `ableton-cli --output json arrangement from-session --scenes "0:24,1:48"` | Expand session scenes into Arrangement using explicit scene durations. |
| `clip_duplicate` | `ableton-cli --output json clip duplicate <track> <src_clip> <dst_clip>` | Duplicate a clip into an empty destination slot. |
| `set_clip_name` | `ableton-cli --output json clip name set <track> <clip> <name>` | Rename a clip. |
| `fire_clip` | `ableton-cli --output json clip fire <track> <clip>` | Launch a clip slot. |
| `stop_clip` | `ableton-cli --output json clip stop <track> <clip>` | Stop a playing clip slot. |
| `list_scenes` | `ableton-cli --output json scenes list` | List scene indexes and names. |
| `create_scene` | `ableton-cli --output json scenes create [--index <index>]` | Create a scene at an index or append. |
| `set_scene_name` | `ableton-cli --output json scenes name set <scene> <name>` | Rename a scene. |
| `fire_scene` | `ableton-cli --output json scenes fire <scene>` | Launch all clip slots on a scene row. |
| `scenes_move` | `ableton-cli --output json scenes move <from> <to>` | Move a scene from one index to another when supported by Live API. |
| `stop_all_clips` | `ableton-cli --output json session stop-all-clips` | Stop all currently playing clips in Session View. |
| `get_browser_tree` | `ableton-cli --output json browser tree [category_type]` | Read browser tree by category filter. |
| `get_browser_items_at_path` | `ableton-cli --output json browser items-at-path <path>` | List browser items at a specific path. |
| `get_browser_item` | `ableton-cli --output json browser item <target>` | Get one browser item by URI or path target. |
| `get_browser_categories` | `ableton-cli --output json browser categories [category_type]` | Read available browser categories. |
| `get_browser_items` | `ableton-cli --output json browser items <path> [--item-type <all,folder,device,loadable>] [--limit <n>] [--offset <n>]` | List browser children with pagination and optional item-type filter. |
| `search_browser_items` | `ableton-cli --output json browser search <query> [--path <path>] [--item-type <all,folder,device,loadable>] [--limit <n>] [--offset <n>] [--exact] [--case-sensitive]` | Search browser items by query across categories or a subtree path. |
| `load_instrument_or_effect` | `ableton-cli --output json browser load <track> <target>` | Load a browser item by URI or path target onto a track. |
| `load_drum_kit` | `ableton-cli --output json browser load-drum-kit <track> <rack_uri> (--kit-uri <uri> | --kit-path <path>)` | Load a drum rack and an explicitly selected kit onto a track. |
| `set_device_parameter` | `ableton-cli --output json device parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>` | Set a device parameter value by selector. |
| `find_synth_devices` | `ableton-cli --output json synth find [--track <track>] [--type <wavetable|drift|meld>]` | Find supported synth devices (Wavetable, Drift, Meld). |
| `list_synth_parameters` | `ableton-cli --output json synth parameters list --track-index <track> --device-index <device>` | List synth parameters with safety metadata and stable refs. |
| `set_synth_parameter_safe` | `ableton-cli --output json synth parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>` | Safely set a synth parameter by selector with strict range validation. |
| `observe_synth_parameters` | `ableton-cli --output json synth observe --track-index <track> --device-index <device>` | Capture one-shot synth parameter snapshot. |
| `list_standard_synth_keys` | `ableton-cli --output json synth <wavetable|drift|meld> keys` | List stable wrapper keys for a standard synth type. |
| `set_standard_synth_parameter_safe` | `ableton-cli --output json synth <wavetable|drift|meld> set <value> --track-index <track> --device-index <device> --parameter-key <key>` | Safely set a standard synth key resolved to native parameter index. |
| `observe_standard_synth_state` | `ableton-cli --output json synth <wavetable|drift|meld> observe --track-index <track> --device-index <device>` | Capture one-shot wrapper state snapshot keyed by stable synth keys. |
| `find_effect_devices` | `ableton-cli --output json effect find [--track <track>] [--type <eq8|limiter|compressor|auto_filter|reverb|utility|roar|hybrid_reverb|shifter>]` | Find supported effect devices (EQ Eight, Limiter, Compressor, Auto Filter, Reverb, Utility, Roar, Hybrid Reverb, Shifter). |
| `list_effect_parameters` | `ableton-cli --output json effect parameters list --track-index <track> --device-index <device>` | List effect parameters with safety metadata and stable refs. |
| `set_effect_parameter_safe` | `ableton-cli --output json effect parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>` | Safely set an effect parameter by selector with strict range validation. |
| `observe_effect_parameters` | `ableton-cli --output json effect observe --track-index <track> --device-index <device>` | Capture one-shot effect parameter snapshot. |
| `list_standard_effect_keys` | `ableton-cli --output json effect <eq8|limiter|compressor|auto-filter|reverb|utility|roar|hybrid-reverb|shifter> keys` | List stable wrapper keys for a standard effect type. |
| `set_standard_effect_parameter_safe` | `ableton-cli --output json effect <eq8|limiter|compressor|auto-filter|reverb|utility|roar|hybrid-reverb|shifter> set <value> --track-index <track> --device-index <device> --parameter-key <key>` | Safely set a standard effect key resolved to native parameter index. |
| `observe_standard_effect_state` | `ableton-cli --output json effect <eq8|limiter|compressor|auto-filter|reverb|utility|roar|hybrid-reverb|shifter> observe --track-index <track> --device-index <device>` | Capture one-shot wrapper state snapshot keyed by stable effect keys. |
| `remix_mastering_plan` | `ableton-cli --output json remix mastering plan --project <remix_project.json>` | Generate a non-destructive master chain plan in the remix manifest. |
| `remix_mastering_qa` | `ableton-cli --output json remix mastering qa --project <remix_project.json> --render <wav>` | Validate offline render analysis and master-chain readiness against targets. |
| `inspect_live_set` | `ableton-cli --output json set inspect --path <set.als>` | Summarize a Live Set file offline: song, tracks, returns, scenes, locators, plug-ins. |
| `lint_live_set` | `ableton-cli --output json set lint --path <set.als>` | Check a Live Set file offline for ID integrity errors and missing samples. |
| `diff_live_set` | `ableton-cli --output json set diff --from <a.als> --to <b.als>` | Compute semantic added/removed/changed deltas between two Live Set files. |
| `write_live_set_automation` | `ableton-cli --output json set automation write --path <set.als> --out <new.als> --track-index <track> --target <target> --points-json '<json>'` | Write one arrangement automation lane into a new Live Set file. |
| `list_live_set_plugin_parameters` | `ableton-cli --output json set plugins params --path <set.als> --track-index <track> --device-index <device> --available` | List a plug-in device's configured parameters and every automatable parameter of the installed plug-in. |
| `configure_live_set_plugin_parameters` | `ableton-cli --output json set plugins configure --path <set.als> --out <new.als> --track-index <track> --device-index <device> --parameter <id-or-name>` | Expose plug-in parameters to Live (Configure) in a new Live Set file so the CLI can set and automate them. |
| `load_live_set_plugin_preset` | `ableton-cli --output json set plugins preset --path <set.als> --out <new.als> --track-index <track> --device-index <device> --preset <preset-file>` | Load a plug-in preset file (.vstpreset, .fxp/.fxb, .aupreset) into a plug-in device of a new Live Set file. |
| `map_live_set_lfo` | `ableton-cli --output json set modulator map --path <set.als> --out <new.als> --track-index <track> --device-index <lfo> --slot <1-8> --target <target>` | Map one slot of Live's built-in Max for Live LFO to a parameter in a new Live Set file. |
| `execute_batch` | `ableton-cli --output json batch run (--steps-file <path> | --steps-json '<json>' | --steps-stdin) [--continue-on-error]` | Execute multiple remote commands in order from JSON input; completed steps are not rolled back. |

## CLI-only commands (not stable actions)

- `ableton-cli doctor`: Validate host, port, and Remote Script installation state.
- `ableton-cli install-remote-script --yes`: Install Remote Script files non-interactively.
- `ableton-cli completion`: Print shell completion guidance.
- `ableton-cli config init`: Create or update local config defaults.
- `ableton-cli config show`: Print effective runtime configuration.
- `ableton-cli config set <key> <value>`: Update one config key (`host`, `port`, `timeout_ms`, `protocol_version`).
- `ableton-cli --protocol-version <n> ...`: Override config protocol version for one invocation.
- `ableton-cli transport toggle`: Toggle play and stop state.
- `ableton-cli transport continue`: Resume from where playback last stopped, without moving the playhead.
- `ableton-cli transport tempo get`: Read current tempo only.
- `ableton-cli track volume get --track-index <track>`: Read current track volume only.
- `ableton-cli session snapshot`: Fetch song/session/tracks/scenes in one call.
- `ableton-cli session diff --from <snapshot-before.json> --to <snapshot-after.json>`: Compute deterministic added/removed/changed session deltas from two snapshots.
- `ableton-cli batch stream`: Execute one JSON request per stdin line and receive one JSON response line for low-latency repeated automation.
- `ableton-cli clip notes quantize <track> <clip> --grid <fraction-or-beats> --strength <0.0-1.0>`: Quantize matching note start times.
- `ableton-cli clip notes humanize <track> <clip> --timing <beats> --velocity <0-127>`: Humanize timing and velocity for matching notes.
- `ableton-cli clip notes velocity-scale <track> <clip> --scale <float> --offset <int>`: Scale and offset note velocities for matching notes.
- `ableton-cli clip notes transpose <track> <clip> --semitones <int>`: Transpose matching note pitches.
- `ableton-cli clip groove get <track> <clip>`: Read groove assignment and amount from a clip.
- `ableton-cli clip groove set <track> <clip> <target>`: Assign a `.agr` groove by browser path or URI.
- `ableton-cli clip groove amount set <track> <clip> <0.0-1.0>`: Set groove amount on a clip.
- `ableton-cli clip groove clear <track> <clip>`: Clear groove assignment from a clip.
- `ableton-cli clip delete <track> <clip>`: Delete the clip in a session slot (destructive).
- `ableton-cli scenes delete <scene>`: Delete a scene, keeping at least one (destructive).
- `ableton-cli clip cut-to-drum-rack (--source-track <track> --source-clip <clip> | --source <uri-or-path>) (--grid <fraction-or-beats> | --slice-count <n>) [--target-track <track>] [--start-pad <pad>] [--create-trigger-clip --trigger-clip-slot <clip>]`: Slice session/browser audio source and map slices into Drum Rack pads.
- `ableton-cli clip cut-to-drum-rack --source-file <path> --transient [--bpm <bpm>] [--max-slices <n>] [--target-track <track>] [--start-pad <pad>] [--create-trigger-clip --trigger-clip-slot <clip>]`: Analyze a local PCM WAV file, slice detected transients, and map slices into Drum Rack pads.
- `ableton-cli remix init --source <abs-wav> --project <dir-or-json>`: Create a remix manifest.
- `ableton-cli audio asset add --project <remix_project.json> --role <role> --path <abs-audio>`: Register a remix asset.
- `ableton-cli audio transient analyze --path <audio-file> --bpm <bpm> [--max-slices <n>]`: Detect transient slice points for audio-to-Drum-Rack workflows.
- `ableton-cli audio sections import --project <remix_project.json> --sections "intro:1-8,chorus:33-48"`: Import a manual section map.
- `ableton-cli remix plan --project <remix_project.json> --style anime-club`: Generate an arrangement plan in the manifest.
- `ableton-cli remix apply --project <remix_project.json> --dry-run`: Print planned batch steps without writing to Live.
- `ableton-cli remix qa --project <remix_project.json>`: Validate remix manifest paths and planning metadata.
- `ableton-cli remix generate drums --project <remix_project.json> --style <style> [--section <name> | --bars <n>] [--seed <n>] [--apply --track <t> --clip <c>]`: Generate a drum pattern and optionally write it to a clip.
- `ableton-cli remix generate bass --project <remix_project.json> --pattern <name> [--key "F minor"] [--follow-chords]`: Generate a bass line, following generated chord roots when present.
- `ableton-cli remix generate chords --project <remix_project.json> --progression "i-VI-III-VII" --key "F minor" [--voicing drop2]`: Expand a progression into voiced chord notes.

Not implemented (these exit `20` with `error.code=NOT_IMPLEMENTED`): `remix setup-sound`, `remix mix-macro`, `remix setup-mix`, `remix setup-returns`, `remix setup-sidechain`, `remix device-chain apply`, `audio stems split`. Each error carries a hint naming the commands that do the job.

Operational note: after `install-remote-script --yes`, reload Ableton's Control Surface assignment (`None` -> `AbletonCliRemote`) or restart Ableton Live to apply updated Remote Script code.

Operational note: verify the active Remote Script via `ableton-cli --output json ping` (`result.remote_script_version`, `result.supported_commands`) before troubleshooting command behavior.

Operational note: run `ableton-cli doctor` to validate protocol/capability integrity when compatibility issues are suspected.

Operational note: ref-aware commands use selectors, not positional track/device/parameter indexes. Track selectors: `--track-index|--track-name|--selected-track|--track-query|--track-ref`. Device selectors: `--device-index|--device-name|--selected-device|--device-query|--device-ref`. Parameter selectors: `--parameter-index|--parameter-name|--parameter-query|--parameter-key|--parameter-ref`.

Operational note: when passing a negative positional value, put every option first and `--` right before the value; options after `--` are read as positional arguments (for example, `track panning set --track-index 0 -- -0.25`, `effect parameter set --track-index 0 --device-index 0 --parameter-index 7 -- -2.0`).

Operational note: standard wrapper commands (`synth <type> ...`, `effect <type> ...`) intentionally fail if required parameter-name keys are missing. If you see `Missing required standard ... keys`, switch to generic indexed commands:
- `ableton-cli --output json effect parameters list --track-index <track> --device-index <device>`
- `ableton-cli --output json effect parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>`
