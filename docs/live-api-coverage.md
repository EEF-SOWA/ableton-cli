# Live API coverage

This page lists which Live Python API members the `lom` commands reach, built against Ableton
Live 12.4.6. The property and method tables below are generated from
`remote_script/AbletonCliRemote/live_backend_parts/lom_tables.py`.

## How the list was built

- The Live Python API is a Boost.Python module inside the Live binary. Running `strings` on the
  binary yields each registered member name followed by its docstring.
- Built-in Remote Scripts ship as Python 3.11 `.pyc` files. Disassembling Push2 `convert.pyc`
  gave the `Live.Conversions` call signatures, and pushbase `message_box_component.pyc` gave
  the dialog button calls.
- `lom describe KIND` then checked every whitelisted name against the running Live. It lists the
  public names an object has that the whitelist does not cover (`unlisted`), and the whitelisted
  names that object lacks (`missing`). On the `device` kind `missing` is long because each
  device type has only its own properties.

## Commands

- `lom get KIND` reads every whitelisted property the object has.
- `lom set KIND PROP VALUE` writes one property. Read-only properties fail with `INVALID_ARGUMENT`.
  Live applies some song switches, such as `session_automation_record`, after the call returns,
  so `lom set` can echo the previous value. Read it again with `lom get`.
- `lom call KIND METHOD [ARGS]` runs any whitelisted method. It is registered as destructive, so
  `--require-confirmation --yes` guards methods that discard data.
- `lom query KIND METHOD [ARGS]` runs only methods marked q below, and works under `--read-only`.
- `lom describe KIND` returns the whitelist, `unlisted` and `missing` for one object.

Results serialize Live objects as `{class, name}` (drum pads add `note`) and value objects
(notes, `BeatTime`, SMPTE time, device I/O) as their scalar fields.

## Target kinds

| Kind | Selectors |
| --- | --- |
| `song`, `application`, `master_track`, `tuning_system`, `browser` | none |
| `track`, `return_track` | `--track` |
| `scene` | `--scene` |
| `clip` (session), `clip_slot` (also empty slots), `arrangement_clip` | `--track --clip` |
| `take_lane` | `--track --index` |
| `groove` | `--index` (groove pool index, see `grooves` on `lom get song`) |
| `cue_point` | `--index` (see `cue_points` on `lom get song`) |
| `device`, `simpler` | `--device-track --device` |
| `parameter` | `--device-track --device --parameter` |
| `envelope` | `--track --clip --device-track --device --parameter` (session clip envelope) |
| `chain`, `drum_pad` | device selectors plus `--chain` or `--note` |

`arrangement_clip` uses the `clip` tables, `return_track` uses the `track` tables, `master_track` uses the `track` tables.

## Properties

| Kind | Properties |
| --- | --- |
| `song` | `back_to_arranger`, `can_jump_to_next_cue`, `can_jump_to_prev_cue`, `can_redo`, `can_undo`, `clip_trigger_quantization`, `cue_points`, `detail_clip`, `draw_mode`, `exclusive_arm`, `exclusive_solo`, `file_path`, `groove_amount`, `grooves`, `highlighted_clip_slot`, `is_ableton_link_enabled`, `is_ableton_link_start_stop_sync_enabled`, `is_counting_in`, `last_event_time`, `loop`, `loop_length`, `loop_start`, `midi_recording_quantization`, `mod_mapping_device`, `mod_mapping_parameter`, `nudge_down`, `nudge_up`, `re_enable_automation_enabled`, `select_on_launch`, `selected_chain`, `selected_parameter`, `selected_scene`, `selected_track`, `session_automation_record`, `session_record_status`, `signature_denominator`, `signature_numerator`, `start_time`, `swing_amount`, `tempo_follower_enabled`, `visible_tracks` |
| `track` | `back_to_arranger`, `can_be_frozen`, `color`, `crossfade_assign`, `current_monitoring_state`, `device_insert_mode`, `fired_slot_index`, `fold_state`, `implicit_arm`, `input_meter_left`, `input_meter_level`, `input_meter_right`, `is_collapsed`, `is_foldable`, `is_frozen`, `is_grouped`, `is_part_of_selection`, `is_visible`, `muted_via_solo`, `name`, `output_meter_left`, `output_meter_level`, `output_meter_right`, `panning_mode`, `performance_impact`, `playing_slot_index`, `take_lanes` |
| `clip` | `color`, `file_path`, `grid_is_triplet`, `grid_quantization`, `has_envelopes`, `is_arrangement_clip`, `is_overdubbing`, `is_session_clip`, `is_take_lane_clip`, `is_triggered`, `launch_mode`, `launch_quantization`, `legato`, `name`, `pitch_fine`, `ram_mode`, `sample_length`, `signature_denominator`, `signature_numerator`, `velocity_amount`, `will_record_on_start` |
| `scene` | `color`, `is_empty`, `is_triggered`, `name`, `tempo`, `tempo_enabled`, `time_signature_denominator`, `time_signature_enabled`, `time_signature_numerator` |
| `chain` | `chain_activator`, `choke_group`, `color`, `color_index`, `is_auto_colored`, `mute`, `muted_via_solo`, `name`, `out_note`, `panning`, `solo`, `volume` |
| `drum_pad` | `mute`, `name`, `note`, `solo` |
| `simpler` | `beats_granulation_resolution`, `beats_transient_envelope`, `beats_transient_loop_mode`, `can_warp_as`, `can_warp_double`, `can_warp_half`, `complex_pro_envelope`, `complex_pro_formants`, `end_marker`, `file_path`, `gain`, `gain_display_string`, `length`, `multi_sample_mode`, `note_pitch_bend_range`, `pad_slicing`, `pitch_bend_range`, `playback_mode`, `playing_position`, `playing_position_enabled`, `retrigger`, `sample_end`, `sample_env_fade_in`, `sample_env_fade_out`, `sample_loop_end`, `sample_loop_fade`, `sample_loop_start`, `sample_rate`, `sample_start`, `selected_slice`, `slices`, `slicing_beat_division`, `slicing_playback_mode`, `slicing_region_count`, `slicing_sensitivity`, `slicing_style`, `start_marker`, `texture_flux`, `texture_grain_size`, `tones_grain_size`, `voices`, `warp_mode`, `warping` |
| `device` | 130 properties: device view, A/B compare, class and latency, racks, Looper, EQ Eight, Max for Live I/O, and Drift, Meld, Roar, Shifter, Hybrid Reverb, Spectral Resonator, Wavetable and CC Control choosers. Run `lom describe device` for the list |
| `application` | `average_process_usage`, `browse_mode`, `current_dialog_button_count`, `current_dialog_message`, `focused_document_view`, `number_of_push_apps_running`, `open_dialog_count`, `peak_process_usage`, `unavailable_features` |
| `parameter` | `automation_state`, `default_value`, `display_value`, `is_enabled`, `is_quantized`, `max`, `min`, `name`, `original_name`, `short_value_items`, `state`, `value`, `value_items` |
| `clip_slot` | `color`, `controls_other_clips`, `has_clip`, `has_stop_button`, `is_group_slot`, `is_playing`, `is_recording`, `is_triggered`, `playing_status`, `will_record_on_start` |
| `take_lane` | `arrangement_clips`, `name` |
| `groove` | `base`, `name`, `quantization_amount`, `random_amount`, `timing_amount`, `velocity_amount` |
| `cue_point` | `name`, `time` |
| `envelope` |  |
| `browser` | `hotswap_target` |
| `tuning_system` | `highest_note`, `lowest_note`, `name`, `note_tunings`, `number_of_notes_in_pseudo_octave`, `pseudo_octave_in_cents`, `reference_pitch` |

## Methods

q marks read-only methods that `lom query` accepts. † marks `Live.Conversions` functions, which
receive the song, and the target object for kinds other than `song`, before the CLI arguments.

Method arguments are JSON values. Besides numbers, strings and enum names, some take:

- `int_list`/`float_list`: a JSON list, such as note IDs `'[3,4]'`.
- `parameter`: a parameter index on the target device.
- `device_parameter`: `[track, device, parameter]`.
- `clip_slot`: `[track, slot]`.
- `browser_item`: a browser URI (contains `:`) or a browser path such as `instruments/Drift`.

`lom describe` shows each method's argument kinds and how many trailing arguments are optional.

| Kind | Methods |
| --- | --- |
| `song` | `continue_playing`, `force_link_beat_time`, `get_beats_loop_length` (q), `get_beats_loop_start` (q), `get_current_beats_song_time` (q), `get_current_smpte_song_time` (q), `get_data` (q), `is_cue_point_selected` (q), `jump_to_next_cue`, `jump_to_prev_cue`, `move_devices_on_track_to_new_drum_rack_pad` (†), `play_selection`, `scrub_by`, `set_data`, `sync_parameter_changes`, `trigger_session_record` |
| `track` | `create_take_lane`, `duplicate_clip_slot`, `get_data` (q), `jump_in_running_session_clip`, `select_instrument`, `set_data` |
| `clip` | `audio_to_midi_clip` (†), `beat_to_sample_time` (q), `create_drum_rack_from_audio_clip` (†), `create_midi_track_with_simpler` (†), `deselect_all_notes`, `duplicate_notes_by_id`, `duplicate_region`, `get_all_notes_extended` (q), `get_notes_by_id` (q), `get_selected_notes_extended` (q), `hide_envelope`, `is_convertible_to_midi` (q†), `move_playing_pos`, `note_number_to_name` (q), `quantize`, `quantize_pitch`, `sample_to_beat_time` (q), `scrub`, `seconds_to_sample_time` (q), `select_all_notes`, `select_envelope_parameter`, `select_notes_by_id`, `set_fire_button_state`, `show_envelope`, `show_loop`, `stop_scrub` |
| `scene` | `fire_as_selected`, `set_fire_button_state` |
| `chain` | `duplicate_device`, `insert_device` |
| `drum_pad` | `create_midi_track_from_drum_pad` (†), `delete_all_chains` |
| `simpler` | `beat_to_sample_time` (q), `clear_slices`, `crop`, `guess_playback_length`, `insert_slice`, `move_slice`, `remove_slice`, `replace_sample`, `reset_slices`, `reverse`, `sample_to_beat_time` (q), `sliced_simpler_to_drum_rack` (†), `warp_as`, `warp_double`, `warp_half` |
| `device` | `add_macro`, `add_parameter_to_modulation_matrix`, `clear`, `copy_pad`, `double_length`, `double_speed`, `export_to_clip_slot`, `get_bank_count` (q), `get_bank_name` (q), `get_bank_parameters` (q), `get_modulation_target_parameter_name` (q), `get_modulation_value` (q), `get_parameter_names` (q), `get_value_item_icons` (q), `half_length`, `half_speed`, `is_parameter_modulatable` (q), `overdub`, `play`, `recall_last_used_variation`, `record`, `remove_macro`, `resend`, `save_preset_to_compare_ab_slot`, `set_modulation_value`, `stop`, `undo` |
| `application` | `available_main_views` (q), `focus_view`, `get_bugfix_version` (q), `get_build_id` (q), `get_major_version` (q), `get_minor_version` (q), `get_variant` (q), `get_version_string` (q), `hide_view`, `is_view_visible` (q), `press_current_dialog_button`, `scroll_view`, `show_view`, `toggle_browse`, `zoom_view` |
| `parameter` | `begin_gesture`, `end_gesture`, `re_enable_automation`, `str_for_value` (q) |
| `clip_slot` | `duplicate_clip_to`, `fire`, `set_fire_button_state`, `stop` |
| `take_lane` | `create_audio_clip`, `create_midi_clip` |
| `cue_point` | `jump` |
| `envelope` | `create_event`, `delete_events_in_range`, `events_in_range` (q), `insert_step`, `value_at_time` (q) |
| `browser` | `full_refresh`, `preview_item`, `relation_to_hotswap_target` (q), `stop_preview` |

## Not reached

- `Song.find_device_position` and `Song.move_device` take device objects as targets. `device move`
  covers moving devices.
- Selection setters (`Song.View.selected_chain`, `RackDevice.View.selected_drum_pad` and
  similar) take objects. The selections are readable through `lom get song` and `lom get device`,
  and `view select` sets track, scene, clip and device selection.
- `Clip.automation_envelopes` returns envelopes that do not name their parameter. Read one envelope
  through the `envelope` kind instead.
- `Application.has_option` raised a C++ exception in Live 12.4.6 for an unknown option name.
- `Application.show_message` and `show_on_the_fly_message` are left out unverified: Live's main
  thread stopped responding right after a test call, while another session was opening a set.
- `Song.scale_intervals`, `root_note` and `scale_name` are covered by `song scale get`. Routing,
  warp markers, notes add/get/remove and envelope writes have dedicated commands.

Left out on purpose:

- control surface plumbing: `get_application`, `get_document`, challenge and encryption helpers,
  `combine_apcs`, `pad_layout`, `store_chosen_bank`, `appointed_device`, `Live.MidiMap`;
- object reference getters (`get_*_reference`) and `canonical_parent`;
- Push visualisation IPC (`device_visualisation`, `view_data`, `channel_id`);
- listener registration (`add_*_listener`), which `session events` and `session watch` cover;
- the legacy tuple note API (`get_notes`, `set_notes`, `get_selected_notes`,
  `replace_selected_notes`, `remove_notes`) and the string routing API (`input_routings` and
  related), superseded by APIs already in use.
