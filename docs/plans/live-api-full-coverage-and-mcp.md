# Plan: full Live API coverage and an MCP server

Status: implemented on branch `codex/live-api-full-coverage`, with these deviations. Notes by ID,
envelope reads and edits, take lanes, grooves, cue points, selection reads and browser preview
became whitelist rows and kinds (`envelope`, `browser`) instead of dedicated commands, so only
`lom_describe` and `lom_query` were added to the remote command set (214). One agent did the
work serially in the main tree. `docs/live-api-coverage.md` and `docs/mcp.md` describe the result.
Baseline: Live 12.4.6, 212 remote commands, 1763 passing tests, 21 uncommitted files holding the
`lom get/set/call` whitelist expansion and `return-tracks rename`.

## 1. Decisions

- Generic first. A Live member goes into the `lom` whitelist (`PROPS`/`METHODS` in
  `remote_script/AbletonCliRemote/live_backend_parts/lom_extended.py`) whenever its arguments and
  result are scalars, enums, flat lists, or one of the two object arguments defined in section 3.
  Whitelist additions leave `EXPECTED_COMMAND_SET_HASH` untouched, so they cost users no forced
  reinstall beyond the one this project already needs.
- A dedicated command exists only for structured input or output: note lists, envelope events,
  browser items, selection state, take lane clips.
- The member lists in `/tmp/live-api-gaps.txt` and `docs/live-api-coverage.md` come from string order
  in the binary. Names such as `region_length`, `transposition_amount`, `scrub_position`, `slice_time`,
  `new_time`, `beat_time_distance` and `loop_jump` are argument names or listener names. Phase 0 adds
  `lom describe`, which returns `dir()` of the real object, and every later item is confirmed with it
  before code is written.
- `rg -w NAME remote_script` misses attributes built with f-strings. Routing
  (`available_*_routing_types`, `*_routing_channel`) and Compressor sidechain are already covered by
  `track routing` and `device sidechain` that way. Check the dedicated command before adding a member.
- MCP lives in this repo as `src/ableton_cli/mcp_server/` behind an optional extra. Tools are
  generated from `COMMAND_DESCRIPTORS` and the Typer command tree, and each call runs the CLI as a
  subprocess with `--output json`.
- The remote command set hash is bumped once per merge wave by the integrator. Implementing agents
  leave the hash test, snapshots and generated files to the integrator (section 6).

## 2. Inventory

Columns: Live member, path (W = whitelist row, D = dedicated command), CLI syntax, risk, live check.
"Live check" runs against the scratch set after `install-remote-script --yes` and a Live restart.

### Phase 0: infrastructure (serial, blocks everything else)

See section 3. Deliverables are `lom describe`, result serialization, optional and list arguments,
object arguments, new target kinds.

### Phase 1: high-value editing (notes, envelopes, parameters, selection)

| Live member | Path | CLI | Risk | Live check |
| --- | --- | --- | --- | --- |
| `Clip.get_all_notes_extended`, `get_selected_notes_extended` | D, extend `clip notes get` | `clip notes get T C --all` and `--selected` (mutually exclusive with the range options) | read | add 3 notes, select 1 in GUI or by `select`, compare counts |
| `Clip.select_notes_by_id` | D | `clip notes select T C --ids 1,2,3` | write, no undo step | `clip notes get --selected` returns the same IDs |
| `Clip.duplicate_notes_by_id(note_ids, destination_time, transposition_amount)` | D | `clip notes duplicate T C --ids 1,2 [--time BEATS] [--transpose N]` | write | note count grows, new notes at `--time` |
| `Clip.duplicate_region(region_start, region_length, destination_time, pitch, transposition_amount)` | D | `clip notes duplicate-region T C --start S --length L --dest D [--pitch P] [--transpose N]` | write | notes appear at D |
| `Clip.remove_notes_extended(from_pitch, pitch_span, from_time, time_span)` | already reached if `clip notes clear` uses it, otherwise switch that command to it | none | destructive | confirm with `rg remove_notes` first |
| `Clip.quantize_pitch(pitch, grid, amount)` | W on `clip` (int, enum `RecordingQuantization` value as int, float) | `lom call clip quantize_pitch 60 5 1.0 --track T --clip C` | write | off-grid note at pitch 60 snaps, pitch 62 stays |
| `Clip.automation_envelopes` | D | `clip envelope list T C` returns device, parameter index, parameter name per envelope | read | after `clip envelope set`, list shows one row |
| `AutomationEnvelope.events_in_range`, `value_at_time` | D | `clip envelope get T C <device+parameter selectors> [--start S --end E] [--at TIME ...]` returns `events: [{time, value, control_coefficients?}]` and `values` for each `--at` | read | values match the points written by `clip envelope set` |
| `AutomationEnvelope.create_event(time, value[, coefficients])` | D | `clip envelope events add T C <selectors> --points-json '[{"time":0,"value":0.5}]'` | write | `clip envelope get` returns the events |
| `AutomationEnvelope.delete_events_in_range(start, end)` | D | `clip envelope events delete T C <selectors> --start S --end E` | destructive | events in range gone, others kept |
| `Clip.View.select_envelope_parameter(parameter)` | D | `clip envelope show T C <selectors>` (calls `show_envelope` then selects) | view only | envelope lane shows the parameter in Live |
| `DeviceParameter`: `name`, `original_name`, `value`, `min`, `max`, `default_value`, `is_enabled`, `is_quantized`, `state`, `automation_state`, `value_items`, `short_value_items` | W, new kind `parameter`, all read-only | `lom get parameter --device-track T --device D --parameter P` | read | compare with `device parameters list` |
| `DeviceParameter.begin_gesture`, `end_gesture`, `re_enable_automation`, `str_for_value(float)` | W methods on `parameter` | `lom call parameter begin_gesture --device-track T --device D --parameter P` | write | with automation arm on, begin, `device parameter set`, end produces one automation segment |
| `Song.View`: `selected_track`, `selected_scene`, `highlighted_clip_slot`, `detail_clip`, `selected_parameter`, `selected_chain`; `RackDevice.View.selected_chain`, `selected_drum_pad`; `Application.View.available_main_views`, `is_view_visible`, `focused_document_view`, `browse_mode` | D | `view state` returns `selected: {track, scene, clip_slot, device, parameter, chain, drum_pad}` as indexes and `views: {name: visible}` | read | select things with `view select`, read them back |
| `RackDevice.View.selected_chain`, `selected_drum_pad` setters | D, extend `view select` | `view select --track T --device D --chain N` and `--drum-pad NOTE` | view only | `view state` echoes the selection |
| `Application.View.hide_view`, `is_view_visible`, `scroll_view`, `zoom_view`, `toggle_browse`, `available_main_views` | W methods on `application` with `holder="view"`. `scroll_view`/`zoom_view` take enum `Application.View.NavDirection` (`up`, `down`, `left`, `right`), view name, bool | `lom call application hide_view Browser`, `lom call application zoom_view right Arranger false` | view only | `view state` visibility flips |

### Phase 2: song, track, clip slot, groove, cue point, rack, devices

| Live member | Path | CLI | Risk | Live check |
| --- | --- | --- | --- | --- |
| `Song.can_undo`, `can_redo`, `song_length`, `is_counting_in` | W read-only on `song` | `lom get song` | read | undo then `can_redo` is true |
| `Song.nudge_up`, `nudge_down` | W bool, `undo=False` | `lom set song nudge_up true` | write, momentary | set true then false while playing |
| `Song.get_current_beats_song_time`, `get_beats_loop_start`, `get_beats_loop_length` | W methods, result `{bars, beats, sub_division, ticks}` through the serializer | `lom call song get_current_beats_song_time` | read | matches `transport position get` |
| `Song.get_current_smpte_song_time(format)` | W method, enum `Song.TimeFormat` (`ms_time`, `smpte_24`, `smpte_25`, `smpte_30`, `smpte_30_drop`, `smpte_29`) | `lom call song get_current_smpte_song_time smpte_25` | read | `{hours, minutes, seconds, frames}` |
| `Song.is_cue_point_selected`, `start_playing`, `continue_playing` (if unreached) | W methods | `lom call song is_cue_point_selected` | write for the play calls | after `arrange cue-jump` it returns true |
| `Song.tuning_system`: `name`, `pseudo_octave_in_cents`, `number_of_notes_in_pseudo_octave`, `lowest_note`, `highest_note`, `reference_pitch`, `note_tunings` | W, new kind `tuning_system`. Scalars and `note_tunings` (float list, writable) are whitelist rows. `lowest_note`/`highest_note`/`reference_pitch` are read-only and serialized as dicts | `lom get tuning_system`, `lom set tuning_system note_tunings '[0,100,...]'` | write changes tuning of the whole set | read on default 12-TET, set and restore one value |
| `Song.scale_intervals` (docstring listed under `scale_information`), `Live.Song.get_all_scales_ordered` | D, extend `song scale get` with `intervals` and add `song scale list` | `song scale list` | read | Major is `[0,2,4,5,7,9,11]` |
| `Song.find_device_position(device, target, position)` | D, reuse inside `device move`. Under `--dry-run` nothing is sent, so the resolved index is returned in the normal result as `resolved_index` | no new syntax | none | move into a rack that refuses the device and read the adjusted index |
| `Track.input_meter_left/right`, `output_meter_left/right` | W read-only floats on `track` | `lom get track --track T` | read | non-zero while playing |
| `Track.View.device_insert_mode`, `is_collapsed`; `Track.View.select_instrument` | W, `holder="view"` | `lom call track select_instrument --track T` | view only | returns true on an instrument track |
| `Track.get_data(key, default)`, `set_data(key, value)` | W methods, string key and JSON scalar value | `lom call track set_data mykey 1 --track T` | write, persisted in the set | set, get returns the value |
| Return and master tracks as `track` targets | W, kinds `return_track` (`--track N`) and `master_track` reusing `PROPS["track"]` and `METHODS["track"]` through `_track_at(("return", N))` and `_main_track()` | `lom get return_track --track 0` | as per property | `name` starts with `A-` |
| Arrangement clips as `clip` targets | W, kind `arrangement_clip` (`--track T --clip INDEX` into `track.arrangement_clips`) reusing the `clip` tables | `lom get arrangement_clip --track 0 --clip 0` | as per property | `is_arrangement_clip` is true |
| `TakeLane.name`, `arrangement_clips`; `Track.take_lanes` | D for the listing, W kind `take_lane` (`--track T --lane N`) for `name` | `track take-lanes list T` returns `[{index, name, clips: [{start_time, end_time, name}]}]` | read | after `lom call track create_take_lane` the list grows |
| `TakeLane.create_midi_clip(start, length)`, `create_audio_clip(path, start)` | W methods on `take_lane` | `lom call take_lane create_midi_clip 0 4 --track T --lane 0` | write | clip shows up in `track take-lanes list` |
| `ClipSlot`: `has_stop_button` (rw), `is_group_slot`, `controls_other_clips`, `has_clip`, `is_playing`, `is_recording`, `is_triggered`, `will_record_on_start`, `playing_status`, `color` | W, new kind `clip_slot` (`--track T --clip SLOT`, works on empty slots) | `lom set clip_slot has_stop_button false --track 0 --clip 1` | write | stop button vanishes in Session view |
| `ClipSlot.fire(record_length, launch_quantization, force_legato)`, `set_fire_button_state(bool)`, `stop` | W methods, the three `fire` arguments optional | `lom call clip_slot fire 4.0 --track 0 --clip 1` | write, records on an armed empty slot | slot records 4 beats then plays |
| `Clip.set_fire_button_state(bool)`, `sample_to_beat_time`, `beat_to_sample_time`, `seconds_to_sample_time`, `sample_to_seconds` if present | W methods on `clip` | `lom call clip sample_to_beat_time 1.0 --track T --clip C` | first is write, rest read | audio clip returns a float |
| `Groove`: `name`, `base`, `quantization_amount`, `timing_amount`, `random_amount`, `velocity_amount`; `GroovePool.grooves` | W, new kind `groove` (`--groove N`). D for `groove list` | `groove list`, `lom set groove timing_amount 50 --groove 0` | write | load a groove with `clip groove set`, set and read back |
| `CuePoint.name` (rw), `time`; `CuePoint.jump` | W, new kind `cue_point` (`--cue N`) | `lom set cue_point name Drop --cue 0`, `lom call cue_point jump --cue 0` | write | `arrangement locator list` shows the name |
| `RackDevice.chain_selector` | W on `device`, `Prop("float", parameter=True)` | `lom set device chain_selector 3 --device-track T --device D` | write | value echoes |
| `RackDevice.visible_drum_pads` | W read-only list on `device`, pads serialized as `{note, name}` | `lom get device ...` | read | 16 pads on a Drum Rack |
| `Device`: `class_name`, `class_display_name`, `type`, `can_have_chains`, `can_have_drum_pads`, `latency_in_samples`, `latency_in_ms` | W read-only on `device`, skip any that `devices list` already returns | `lom get device ...` | read | values present |
| Wavetable `is_parameter_modulatable(param)`, `add_parameter_to_modulation_matrix(param)`, `get_modulation_value(target, source)`, `set_modulation_value(target, source, value)`, `get_modulation_target_parameter_name(index)` | W methods on `device` using the `parameter` object argument and enum `WavetableDevice.ModulationSource` | `lom call device add_parameter_to_modulation_matrix 12 --device-track T --device D` | write | `visible_modulation_target_names` grows, value reads back |
| Looper `export_to_clip_slot(slot)` | W method on `device` using the `clip_slot` object argument | `lom call device export_to_clip_slot '[0,2]' ...` | write, fills a slot | record a short loop, export, `clip props get` finds the clip |
| MaxDevice `get_bank_count`, `get_bank_name(i)`, `get_bank_parameters(i)`, `get_value_item_icons(param)`, `audio_inputs`, `audio_outputs` | W methods and read-only lists on `device` | `lom call device get_bank_parameters 0 ...` | read | load a Max for Live device, list of ints |
| PluginDevice `get_parameter_names(begin, end)` | W method on `device` | `lom call device get_parameter_names 0 16 ...` | read | load any VST3, names returned |
| CC Control `resend` | W method on `device` | `lom call device resend ...` | write, sends MIDI | no error |
| Simpler `View.selected_slice` (rw), `View.sample_loop_start`, `sample_loop_end`, `sample_loop_fade`, `sample_env_fade_in`, `sample_env_fade_out`, `sample_start`, `sample_end`; `Sample`: `file_path`, `length`, `sample_rate`, `gain`, `warping`, `warp_mode`, `start_marker`, `end_marker` where unreached | W on `simpler` with `holder="view"` or `holder="sample"` | `lom set simpler selected_slice 44100 ...` | write | slice highlight moves |

### Phase 3: browser, application, leftovers

| Live member | Path | CLI | Risk | Live check |
| --- | --- | --- | --- | --- |
| `Browser.preview_item(item)`, `stop_preview` | D, resolve the item with the lookup `browser load` already uses | `browser preview TARGET`, `browser preview-stop` | plays audio | audible preview, then silence |
| `Browser.hotswap_target`, `relation_to_hotswap_target(item)`, `Application.View.browse_mode` | D | `browser hotswap get [TARGET]` returns target class and name, `browse_mode`, and the relation when TARGET is given | read | `lom call application toggle_browse`, then get |
| `Browser.current_project`, `max_for_live`, `user_folders`, `legacy_libraries` | D, add the roots to the existing catalog root table in `browser_catalog.py` so `browser tree/items/search/load` reach them | existing `browser` commands | read | `browser tree` lists the new roots |
| `BrowserItem.is_selected` | D, add the field to `browser item` | none | read | field present |
| `Application.has_option(name)` | W method on `application` | `lom call application has_option _PluginAutoPopulateThreshold` | read | false on a default install |
| `Application.show_on_the_fly_message(text)` | W method on `application`, if `lom describe` confirms it | `lom call application show_on_the_fly_message hello` | shows status text | text in Live's status bar |
| `Song.View` leftovers confirmed by `lom describe` (for example `mod_mapping_parameter` presence as a bool in `view state`) | D field | none | read | field present |
| Anything else `lom describe` reports as public and not whitelisted on the kinds above | W | per member | per member | per member |

After Phase 3, `docs/live-api-coverage.md` "Not reached yet" holds only the skip list of section 7.

## 3. Infrastructure changes (Phase 0)

All in `lom_extended.py`, `command_backend_handlers_extended.py`, `src/ableton_cli/commands/lom.py`
and `command_registry.py` unless noted.

1. `lom describe KIND [selectors]` (new remote command `lom_describe`, read). Result:
   `{target, props: {name: {kind, read_only, names?}}, methods: {name: [param kinds]}, unlisted: [...]}`.
   `unlisted` is `sorted(n for n in dir(obj) + dir(each holder) if not n.startswith("_"))` minus
   whitelisted names and minus names ending in `_listener` or `_has_listener`. This is the audit tool
   for every later phase and for the final coverage doc.
2. Result serialization. Replace the scalar-only return in `lom_call` and the `list` branch of
   `_from_live` with one `_serialize(value)`: scalars pass through, tuples, lists and Live vectors
   become lists (recursive), objects with `bars/beats/sub_division/ticks` or
   `hours/minutes/seconds/frames` become dicts, `DrumPad` becomes `{note, name}`, any other Live
   object becomes `{"class": type(obj).__name__, "name": str(getattr(obj, "name", ""))}`. This makes
   `create_take_lane` return the lane and unblocks every list-returning method.
3. Method arguments.
   - `Method.optional: int = 0`, the count of trailing parameters that may be omitted.
   - `Prop("int_list")` and `Prop("float_list")` for JSON arrays (`note_tunings`). Elements are
     converted with `int()` or `float()` strictly, because Boost.Python rejects the wrong numeric type.
   - `Prop("any")` for JSON scalars (`set_data` value).
   - Object arguments resolved in `lom_call` because they need the backend context:
     `Prop("parameter")` is an index into the target device's `parameters`;
     `Prop("clip_slot")` is `[track, slot]`.
   - Module-level enums for arguments already work through `Prop.enum`.
4. New target kinds and selectors. `_target` validates, `_lom_target` resolves:
   `parameter` (device selectors plus `--parameter N`), `clip_slot` (`--track --clip`),
   `arrangement_clip` (`--track --clip`), `return_track` (`--track`), `master_track`, `take_lane`
   (`--track --lane N`), `groove` (`--groove N`), `cue_point` (`--cue N`), `tuning_system`.
   `arrangement_clip`, `return_track` and `master_track` alias the `clip` and `track` tables, they get
   no tables of their own. New CLI options: `--parameter`, `--lane`, `--groove`, `--cue`. The same four
   keys are added to the `lom_get/lom_set/lom_call/lom_describe` client specs.
   A missing object (no tuning system, no groove at that index) raises `INVALID_ARGUMENT` with a hint
   naming the listing command.
5. `lom_extended.py` is at 940 lines. Move `Prop`, `Method`, `PROPS`, `METHODS` and the shared tuples
   into `live_backend_parts/lom_tables.py` in Phase 0, before the tables grow. The move is mechanical
   and gives the whitelist work package a file of its own.
6. `lom call` stays registered as destructive. Read-only methods (`get_*`, `is_*`, `has_option`,
   `str_for_value`) stay blocked under `--read-only`. Add `Method.read_only: bool = False` and a new
   read command `lom query KIND METHOD [ARGS]` (remote `lom_query`) that accepts only methods flagged
   `read_only`. `lom call` accepts both. MCP gets a correct `readOnlyHint` from this split.
7. Tests in `tests/test_lom_extended.py` against stub objects: serializer cases, optional arguments,
   list coercion, each new kind's selector validation, `lom describe` output, `lom query` refusing a
   mutating method.

Phase 0 adds remote commands `lom_describe` and `lom_query` (212 becomes 214).

## 4. Dedicated commands summary

New remote commands, to be added to `command_backend_contract.py`, `command_backend_registry.py`,
a handler module, `command_registry.py` (descriptor plus client spec) and a `commands/` module.

| Command | Remote | Side effect | Owner file (backend) |
| --- | --- | --- | --- |
| `clip notes select` | `clip_notes_select` | write | `clip_notes.py` |
| `clip notes duplicate` | `clip_notes_duplicate` | write | `clip_notes.py` |
| `clip notes duplicate-region` | `clip_notes_duplicate_region` | write | `clip_notes.py` |
| `clip envelope list` | `clip_envelope_list` | read | `clip_envelopes.py` |
| `clip envelope get` | `clip_envelope_get` | read | `clip_envelopes.py` |
| `clip envelope events add` | `clip_envelope_events_add` | write | `clip_envelopes.py` |
| `clip envelope events delete` | `clip_envelope_events_delete` | destructive | `clip_envelopes.py` |
| `clip envelope show` | `clip_envelope_show` | write | `clip_envelopes.py` |
| `view state` | `view_state_get` | read | new `view_state.py` |
| `track take-lanes list` | `track_take_lanes_list` | read | new `song_extras.py` |
| `groove list` | `groove_list` | read | new `song_extras.py` |
| `song scale list` | `song_scale_list` | read | new `song_extras.py` |
| `browser preview` | `browser_preview` | write | new `browser_preview.py` |
| `browser preview-stop` | `browser_preview_stop` | write | new `browser_preview.py` |
| `browser hotswap get` | `browser_hotswap_get` | read | new `browser_preview.py` |

Extended in place, no new remote command: `clip notes get --all/--selected` (new optional payload
key), `view select --chain/--drum-pad`, `device move` result field `resolved_index`, `song scale get`
field `intervals`, `browser item` field `is_selected`, browser roots. Added result fields are additive
contract changes and still need snapshot regeneration.

Rules for every dedicated command: validate in the handler before touching Live, reuse the selector
option types of the neighbouring command (envelope commands reuse the device and parameter options
in `commands/clip/_envelope_commands.py`), wrap `RuntimeError` from Live as `INVALID_ARGUMENT`, raise
`not_supported_by_live_api` when `getattr(obj, name, None)` is missing, add a stable action row in
`actions.py`, and test with stubs in a new `tests/test_<feature>.py`.

Final remote command count: 214 after Phase 0 plus 15 gives 229. The integrator sets the real number.

## 5. MCP server

### Location and packaging

In this repo. The tool list is derived from `COMMAND_DESCRIPTORS` and the Typer tree, so a separate
repo would drift on every new command, and one gate (`dev_checks`) can then prove the two agree.
`melodyne-mcp` is a single `server.py` with hand-written `@mcp.tool()` functions and a
`[project.scripts]` entry. That style fits 18 tools and does not fit 300 generated ones, so only its
packaging and install line are copied.

- Package `src/ableton_cli/mcp_server/` (the name avoids shadowing the `mcp` distribution):
  `__init__.py`, `tools.py` (tool generation), `runner.py` (subprocess call), `server.py` (`main`).
- `pyproject.toml`: `[project.optional-dependencies] mcp = ["mcp>=1.2,<2"]`, the same requirement in
  the `dev` group so tests run, and `[project.scripts] ableton-cli-mcp = "ableton_cli.mcp_server.server:main"`.
  `server.py` imports `mcp` inside `main` and exits with a one-line install hint when it is missing.
  First step of the work package: confirm `mcp` installs on Python 3.14 with `uv sync`.
- `tests/test_layering.py` and `.quality-harness.yml`: register `mcp_server` as a top layer that may
  import `command_registry`, `app_factory` and `actions`, and that nothing imports.

### Tool generation

- Source of truth: walk the Click group built by `app_factory` with plugins off, exactly as
  `tools/command_surface.py` does. Each leaf with a row in `COMMAND_DESCRIPTORS` becomes one tool.
- Name: the command name with spaces and dashes replaced by underscores (`clip notes add` becomes
  `clip_notes_add`). A test asserts the names are unique and match `^[a-z0-9_]{1,64}$`. Where
  `STABLE_ACTION_MAPPINGS` has an action for the command, the description starts with
  `Action: <name>.` so agents trained on `skill-actions.md` find it.
- Description: the command's help text, first paragraph.
- `inputSchema` from `click.Parameter` objects: `INT` to `integer`, `FLOAT` to `number`, flags to
  `boolean`, `Choice` to `enum`, `multiple` or `nargs=-1` to `array`, everything else `string`.
  `required` follows `param.required`. Property names are the Python parameter names. Help text
  becomes the property description.
- Call path: tool arguments are turned back into argv in declaration order (arguments positionally,
  options by their first long flag, false flags omitted, arrays repeated) and run as
  `[sys.executable, "-m", "ableton_cli", "--output", "json", ...globals, *command, *argv]`.
  Add a three-line `src/ableton_cli/__main__.py` calling `cli.main`. Options are placed before
  positionals and followed by `--` so negative numbers stay values.
  A subprocess is chosen because the CLI keeps per-invocation state on the Click context, already
  guarantees the envelope and exit codes, and costs about 150 ms per call.
- `lom_get`, `lom_set`, `lom_query`, `lom_call` and `lom_describe` come out of the same generator. Their
  `value` and `args` properties are typed as any JSON value and are passed through `json.dumps`.
- Not exposed: `completion`, `config init`, `config set`, `install-remote-script`, `install-skill`,
  `plugins install/sync/uninstall/update`, `session watch`, `batch stream` (streaming or
  machine-setup commands). The exclusion list is one tuple in `tools.py` and a test asserts every
  other descriptor has a tool.
- Size control: 300 tool schemas are large for a client context. `ableton-cli-mcp --groups a,b,c` (and
  `ABLETON_CLI_MCP_GROUPS`) keeps only commands whose first word is listed. The default is every
  group except `remix`, `audio`, `plugins`, `config` and `set` (offline tooling). A test prints and pins
  the default tool count. shortcut: no search-style meta tools, add them if clients truncate the list.

### Safety and annotations

| `SideEffectSpec.kind` | `readOnlyHint` | `destructiveHint` | `idempotentHint` |
| --- | --- | --- | --- |
| `read` | true | false | true |
| `write` | false | false | false |
| `destructive` | false | true | false |

`openWorldHint` is false for all tools.

- Every call passes `--require-confirmation`. Tools for destructive commands get an extra boolean
  `confirm` property, and `--yes` is passed only when it is true. Without it the CLI refuses with its
  normal error envelope, which the tool returns as an error telling the client to resend with
  `confirm: true`.
- `ableton-cli-mcp --read-only` lists only `read` tools and passes `--read-only` to each call.
- Global options exposed on every tool as optional properties: `timeout_ms`, `compact`, `dry_run`.
  `--host`, `--port` and `--auth-token` come from the server's own flags or the normal config file.
  They are never tool arguments, so a model cannot point the CLI at another host.
- Subprocess timeout is `timeout_ms` (default from config) plus 5 s. Expiry returns an error result
  with code `TIMEOUT` and kills the child.

### Result and error mapping

- stdout is parsed as the JSON envelope. `ok: true` returns `structuredContent = envelope["result"]`
  and a text block with the same JSON.
- `ok: false` returns `isError: true` with the text `<code>: <message>. Hint: <hint>` and
  `structuredContent = envelope["error"]` plus `exit_code`.
- Unparseable stdout returns `isError: true` with the last 2000 characters of stderr.

### Implementation notes

Use `mcp.server.lowlevel.Server` with `list_tools` and `call_tool` handlers, because FastMCP derives
schemas from Python signatures and these schemas are data. Transport is stdio only.

### Tests (no Live, no network)

`tests/test_mcp_tools.py` and `tests/test_mcp_server.py`:

- every non-excluded descriptor has exactly one tool, annotations match `side_effect`;
- schema golden cases for `clip notes add`, `lom set`, `track volume set` and a destructive command;
- argv round trip: generated argv parsed by the real Click command with a fake client yields the
  original arguments, including negative numbers, arrays and flags;
- runner tests with an injected fake `run` function covering ok, error envelope, timeout, garbage;
- confirmation: destructive tool without `confirm` produces argv with no `--yes`;
- one in-memory session test with `mcp.shared.memory.create_connected_server_and_client_session`
  that lists tools and calls `ping` against the fake runner;
- one real subprocess test using the existing `--replay` transport fixture so the full path runs
  without Live.

### Docs and install

- New `docs/mcp.md` (tool naming, groups, safety, error mapping) linked from `README.md`, and a short
  section in `skills/ableton-cli/SKILL.md` through its generator if that file is generated.
- Install lines to document:

      uv tool install -e '/Users/<you>/dev/ableton-cli[mcp]' --reinstall
      codex mcp add ableton -- ableton-cli-mcp
      claude mcp add ableton -- ableton-cli-mcp
      # without a tool install
      codex mcp add ableton -- uv --directory /path/to/ableton-cli run --extra mcp ableton-cli-mcp

- `ableton-cli-mcp` is a new public entry point: add it to `tests/test_readme_structure.py`
  expectations if the README surface is pinned, and to the build check (`uv run python -m build`).

## 6. Execution order and work packages

Agents share one directory by default, and the 2-minute gate runs the whole suite, so half-finished
edits from one agent break another agent's gate. Each work package therefore runs in its own git
worktree and branch, and one integrator merges.

Step 0 (integrator, main tree): run the gate on the current tree, commit the 21 files on branch
`codex/live-api-full-coverage` with the user's approval, since worktrees need a committed base.

| WP | Scope | Files it owns | Starts after |
| --- | --- | --- | --- |
| WP0 | Phase 0 infrastructure | `lom_extended.py`, new `lom_tables.py`, `command_backend_handlers_extended.py`, `commands/lom.py`, `tests/test_lom_extended.py` | Step 0 |
| WP-MCP | Section 5 | `src/ableton_cli/mcp_server/**`, `__main__.py`, `pyproject.toml`, `tests/test_mcp_*.py`, `docs/mcp.md` | Step 0, parallel with WP0 |
| WP1 | Every W row of phases 1 to 3 | `lom_tables.py`, `tests/test_lom_tables.py` (new), tables in `docs/live-api-coverage.md` | WP0 merged |
| WP2 | Notes by ID | `clip_notes.py`, notes handlers, `commands/clip/` notes module, `tests/test_clip_notes_by_id.py` | WP0 merged |
| WP3 | Envelope read and events | `clip_envelopes.py`, `command_backend_handlers_envelopes.py`, `commands/clip/_envelope_commands.py`, `tests/test_clip_envelope_events.py` | WP0 merged |
| WP4 | `view state`, `view select` extension, browser preview, hotswap, roots, `is_selected` | new `view_state.py`, new `browser_preview.py`, `browser_catalog.py`, `view_select` in `lom_extended.py`, browser and view command modules | WP0 merged |
| WP5 | `track take-lanes list`, `groove list`, `song scale list`, `song scale get` intervals, `device move` resolved index | new `song_extras.py`, new handler module, new command module, the two touched existing functions | WP0 merged |
| WP-INT | Merge, artifacts, Live verification, coverage doc | everything in the hotspot list below | continuous |

WP1 to WP5 and WP-MCP run in parallel (six agents plus the integrator).

Shared hotspots and their rule:

- `command_registry.py`, `command_backend_contract.py`, `command_backend_registry.py`,
  `live_backend.py` composition, `actions.py`, `app.py` wiring: each WP adds only its own rows. Rows
  are sorted by name, so merges are mechanical.
- Generated or pinned files: `tests/snapshots/*.json`, `src/ableton_cli/client/_client_generated.py`,
  `skills/ableton-cli/SKILL.md`, `docs/skills/skill-actions.md`, `README.md` command tables,
  `tests/test_command_set_hash_stability.py`, `quality-harness-baseline.json`. A WP may regenerate
  them inside its worktree to get its gate green. On merge the integrator discards both sides and
  regenerates:

      uv run python tools/generate_client_methods.py
      uv run python tools/update_public_contract_snapshot.py
      uv run python tools/update_command_surface_snapshot.py
      uv run python tools/generate_skill_docs.py

  then sets `EXPECTED_COMMAND_SET_HASH` and `EXPECTED_REMOTE_COMMAND_COUNT` from the test failure
  message and appends one "Changed again for ..." comment line per wave.
- Live is a single instance bound to the main tree's Remote Script. Only the integrator runs
  `ableton-cli install-remote-script --yes`, restarts Live (quit, `lom call application
  press_current_dialog_button 0`, `open -a 'Ableton Live 12 Suite'`, `wait-ready`) and executes the
  "Live check" column. Each WP hands over its checks as a shell script `docs/plans/live-checks/<wp>.sh`
  that prints one JSON line per check. Failures go back to the owning WP with the envelope output.
- Merge order: WP0, WP1, WP2, WP3, WP5, WP4, WP-MCP. WP-MCP merges last so its pinned tool count and
  golden schemas are refreshed once against the final command set.
- `docs/live-api-coverage.md`: WP1 owns the tables. The integrator rewrites "Not reached yet" at the
  end from `lom describe` output across all kinds on a set that contains one of each device type.

Wave plan: wave A is WP0 (one reinstall and restart). Wave B is WP1 to WP5 (one hash bump, one
reinstall). Wave C is WP-MCP plus final docs.

## 7. Skipped members and why

- Control surface plumbing: `get_application`, `get_document`, `get_random_int`, `key_index`,
  `encrypt_challenge`, `encrypt_challenge2`, `combine_apcs`, `pad_layout`, `store_chosen_bank`,
  `appointed_device`, `Live.MidiMap.*` (`forward_midi_note`, `forward_midi_cc`, `forward_midi_pitchbend`,
  feedback rules, `value_pair_map`, `delay_in_ms`), playhead and velocity-level objects
  (`step_length`, `wrap_around`, `aftertouch_ramp_length`, `last_played_level`). They configure a
  hardware script's MIDI map or handshake and have no meaning for a CLI request.
- Object reference getters (`get_*_reference`) and `attached_object`. They return Max for Live
  object handles that cannot cross the JSONL protocol.
- Push visualisation IPC: `device_visualisation`, `view_data`, `get_view_data`, `channel_type`,
  `channel_id`, `client_id`.
- Listener registration (`add_*_listener`, `*_has_listener`, `bank_parameters_changed`, `loop_jump`,
  `hotswap_target` as an event). `session events` and `session watch` are the event surface.
- Debug hooks: `debug_server`, `configure_warnings`, `sync_parameter_changes`, `textname` lookups.
- Legacy APIs superseded by ones already used: tuple note API (`get_selected_notes`,
  `replace_selected_notes`, `remove_notes`, `get_notes`, `set_notes`), string routing API
  (`current_input_routing`, `input_routings`, `input_sub_routings` and the output forms).
- Names that are argument names or enum members in the strings dump: `region_length`,
  `transposition_amount`, `scrub_position`, `slice_time`, `new_time`, `beat_time_distance`,
  `force_legato`, `midi_pitch`, `arg5` and the enum member lines.
- `Application.get_*_version` style calls already whitelisted stay as they are.

If `lom describe` shows that a skipped name is a real public member with a CLI use, it moves to WP1.

## 8. Acceptance gates

Every phase:

    uv run python -m ableton_cli.dev_checks
    uv run ruff check .
    uv run ruff format --check .
    uv run python tools/generate_skill_docs.py && git diff --exit-code

| Phase | Additional gate |
| --- | --- |
| Step 0 | gate green on the uncommitted baseline, baseline committed |
| Phase 0 | `lom describe` works live for all kinds; `lom call track create_take_lane` returns the lane dict; `lom query` runs under `--read-only` and `lom call` is refused there; `doctor` reports matching command set hash after reinstall |
| Phase 1 | every row's Live check passes on the scratch set; note IDs round-trip through `get`, `select`, `duplicate`; envelope events written by `events add` equal those read by `get` within 1e-6; `song undo` reverts each write that the table marks as an undo step |
| Phase 2 | every row's Live check passes; device-specific rows are checked on a set with Wavetable, Looper, Drum Rack, Simpler, CC Control, one Max for Live device and one VST3 plug-in loaded through `browser load` |
| Phase 3 | `browser tree` shows the four new roots; preview starts and stops; `lom describe` `unlisted` for each kind contains only names in section 7 or names documented as dedicated-command coverage; `docs/live-api-coverage.md` updated |
| MCP | new tests pass with `ABLETON_CLI_PLUGINS=off`; `uv run python -m build` succeeds; `ableton-cli-mcp` registered in Codex lists tools; against running Live: `ping`, `tracks_list`, `lom_get` succeed, `clip_delete` without `confirm` returns an error result and with `confirm: true` deletes; `--read-only` server lists no write tools |

Handoff of each WP follows the AGENTS.md handoff list: changed files, contract impact, checks run,
checks skipped, Live checks still pending for the integrator.

## 9. Open points for the user

- Step 0 commits the current uncommitted work. If committing is unwanted, all agents work in the
  shared tree instead, strictly on the files of the ownership table, and only the integrator runs the
  gate.
- The hash bump forces every installed Remote Script to be reinstalled. Two bumps are planned
  (after WP0 and after wave B). They can be collapsed into one by holding the WP0 Live check until
  wave B is merged.
- Default MCP groups exclude `remix`, `audio`, `plugins`, `config` and `set`. Say so if those should be
  on by default.

