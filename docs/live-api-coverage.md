# Live API coverage

This page lists which Live Python API members `lom get`, `lom set` and `lom call` reach, and
which documented members no command reaches yet. It was built against Ableton Live 12.4.6.

## How the list was built

- The Live Python API is a Boost.Python module inside the Live binary. Running `strings` on the
  binary yields each registered member name followed by its docstring, grouped near the owning
  class docstring.
- Built-in Remote Scripts ship as Python 3.11 `.pyc` files. Disassembling Push2 `convert.pyc`
  gave the `Live.Conversions` call signatures, and pushbase `message_box_component.pyc` gave
  the dialog button calls.
- Each name was compared with the names the Remote Script already uses.

Member-to-class grouping comes from string order in the binary, so some members sit under a
neighbouring class. The new properties and methods were checked against stub objects in tests.
A subset was exercised against Live 12.4.6, including device, Simpler, clip and application
reads, `audio_to_midi_clip`, `create_midi_track_with_simpler` and `sliced_simpler_to_drum_rack`.

## `lom get` and `lom set` properties

Read-only properties fail `lom set` with `INVALID_ARGUMENT`. `lom get device` returns only the
properties the selected device has. Live applies some song switches, such as
`session_automation_record`, after the call returns, so `lom set` can echo the previous value.
Read it again with `lom get`.

| Kind | Properties |
| --- | --- |
| `song` | `back_to_arranger`, `can_jump_to_next_cue`, `can_jump_to_prev_cue`, `clip_trigger_quantization`, `draw_mode`, `exclusive_arm`, `exclusive_solo`, `groove_amount`, `is_ableton_link_enabled`, `is_ableton_link_start_stop_sync_enabled`, `last_event_time`, `loop`, `loop_length`, `loop_start`, `midi_recording_quantization`, `re_enable_automation_enabled`, `select_on_launch`, `session_automation_record`, `session_record_status`, `signature_denominator`, `signature_numerator`, `swing_amount`, `tempo_follower_enabled` |
| `track` | `can_be_frozen`, `color`, `crossfade_assign`, `current_monitoring_state`, `fired_slot_index`, `fold_state`, `implicit_arm`, `input_meter_level`, `is_foldable`, `is_frozen`, `is_grouped`, `is_part_of_selection`, `is_visible`, `muted_via_solo`, `name`, `output_meter_level`, `panning_mode`, `performance_impact`, `playing_slot_index` |
| `clip` | `color`, `grid_is_triplet`, `grid_quantization`, `has_envelopes`, `is_arrangement_clip`, `is_overdubbing`, `is_session_clip`, `is_take_lane_clip`, `is_triggered`, `launch_mode`, `launch_quantization`, `legato`, `name`, `pitch_fine`, `ram_mode`, `sample_length`, `signature_denominator`, `signature_numerator`, `velocity_amount`, `will_record_on_start` |
| `scene` | `color`, `is_empty`, `name`, `tempo`, `tempo_enabled`, `time_signature_denominator`, `time_signature_enabled`, `time_signature_numerator` |
| `chain` | `chain_activator`, `choke_group`, `color`, `color_index`, `is_auto_colored`, `mute`, `muted_via_solo`, `name`, `out_note`, `panning`, `solo`, `volume` |
| `drum_pad` | `mute`, `name`, `solo` |
| `simpler` | `beats_granulation_resolution`, `beats_transient_envelope`, `beats_transient_loop_mode`, `can_warp_as`, `can_warp_double`, `can_warp_half`, `complex_pro_envelope`, `complex_pro_formants`, `multi_sample_mode`, `note_pitch_bend_range`, `pad_slicing`, `pitch_bend_range`, `playback_mode`, `playing_position_enabled`, `retrigger`, `slices`, `slicing_beat_division`, `slicing_playback_mode`, `slicing_region_count`, `slicing_sensitivity`, `slicing_style`, `texture_flux`, `texture_grain_size`, `tones_grain_size`, `voices` |
| `device` | Device view (`is_collapsed`), A/B compare (`can_compare_ab`, `is_using_compare_preset_b`), racks (`can_show_chains`, `has_drum_pads`, `has_macro_mappings`, `macros_mapped`, `visible_macro_count`, `is_showing_chains`, `is_showing_chain_devices`, `drum_pads_scroll_position`), plug-ins (`is_editor_open`), Looper (`overdub_after_record`, `record_length_index`, `record_length_list`), EQ Eight (`global_mode`, `edit_mode`, `oversample`, `selected_band`), Drift, Meld, Roar, Shifter, Hybrid Reverb, Spectral Resonator and Wavetable choosers (`*_index` with its `*_list`, voices, unison, filter routing, modulation matrix), CC Control custom targets (`custom_bool_target`, `custom_float_target_0` to `custom_float_target_11`) |
| `application` | `average_process_usage`, `browse_mode`, `current_dialog_button_count`, `current_dialog_message`, `focused_document_view`, `number_of_push_apps_running`, `open_dialog_count`, `peak_process_usage`, `unavailable_features` |

## `lom call` methods

Methods marked with a dagger come from `Live.Conversions` and receive the song, and the target object
for kinds other than `song`, before the CLI arguments.

| Kind | Methods |
| --- | --- |
| `song` | `force_link_beat_time`, `jump_to_next_cue`, `jump_to_prev_cue`, `play_selection`, `scrub_by BEATS`, `trigger_session_record`, `move_devices_on_track_to_new_drum_rack_pad TRACK_INDEX` † |
| `track` | `create_take_lane`, `duplicate_clip_slot INDEX`, `jump_in_running_session_clip BEATS` |
| `scene` | `fire_as_selected` |
| `clip` | `deselect_all_notes`, `select_all_notes`, `move_playing_pos BEATS`, `scrub TIME`, `stop_scrub`, `show_envelope`, `hide_envelope`, `show_loop`, `audio_to_midi_clip harmony_to_midi\|melody_to_midi\|drums_to_midi` †, `is_convertible_to_midi` †, `create_midi_track_with_simpler` †, `create_drum_rack_from_audio_clip` † |
| `chain` | `duplicate_device INDEX` |
| `drum_pad` | `delete_all_chains`, `create_midi_track_from_drum_pad` † |
| `simpler` | `crop`, `reverse`, `warp_as BEATS`, `warp_double`, `warp_half`, `guess_playback_length`, `insert_slice FRAME`, `move_slice OLD_FRAME NEW_FRAME`, `remove_slice FRAME`, `clear_slices`, `reset_slices`, `sliced_simpler_to_drum_rack` † |
| `device` | Looper (`record`, `overdub`, `play`, `stop`, `clear`, `undo`, `double_speed`, `half_speed`, `double_length`, `half_length`), racks (`add_macro`, `remove_macro`, `copy_pad SOURCE DEST`, `recall_last_used_variation`), A/B compare (`save_preset_to_compare_ab_slot`) |
| `application` | `get_version_string`, `get_major_version`, `get_minor_version`, `get_bugfix_version`, `get_variant`, `get_build_id`, `press_current_dialog_button INDEX` |

`lom call` is registered as destructive. Pass `--require-confirmation --yes` when a guarded run
should refuse methods that discard data, such as Looper `clear`, `clear_slices` and
`delete_all_chains`.

## Not reached yet

About 220 documented members are still unreached after the additions above. Some of them are
used by dedicated commands under a different access path, such as routing commands, so this
list overstates the real gap.

- Clip notes by ID: `get_all_notes_extended`, `get_selected_notes_extended`, `select_notes_by_id`,
  `remove_notes_extended`, `replace_selected_notes`, `quantize_pitch`, `note_ids`.
- Clip envelopes: `automation_envelope`, `value_at_time`, `events_in_range`,
  `delete_events_in_range`, `create_event`, `select_envelope_parameter`.
- Clip warp and playback: `warp_marker`, `beat_time_distance`, `loop_jump`, `scrub_position`,
  `set_fire_button_state`, `region_length`.
- Song: `find_device_position`, `tuning_system` and its note tunings, `scale_information`,
  `nudge_up`, `nudge_down`, `get_current_beats_song_time`, `get_current_smpte_song_time`,
  `can_redo`, `is_cue_point_selected`, `visible_tracks`, `selected_parameter`.
- Track: meter channels (`input_meter_left` and similar) and take lane data.
- Device parameters: `begin_gesture`, `end_gesture`, `short_value_items`.
- Wavetable modulation matrix: `add_parameter_to_modulation_matrix`, `set_modulation_value`,
  `is_parameter_modulatable`.
- Looper `export_to_clip_slot`.
- Rack selection: `selected_chain`, `selected_drum_pad`, `visible_drum_pads`, `chain_selector`.
- Groove pool: `quantization_amount`, `timing_amount`, `random_amount`.
- Browser: `preview_item`, `stop_preview`, `hotswap_target`, `relation_to_hotswap_target`,
  `current_project`, `max_for_live`, `user_folders`.
- Application view: `available_main_views`, `is_view_visible`, `hide_view`, `scroll_view`,
  `zoom_view`, `toggle_browse`.
- Max for Live devices: `get_bank_count`, `get_bank_name`, `get_bank_parameters`.
- Plug-in devices: `get_parameter_names`.

Control surface internals (challenge and encryption helpers, Push pad layout, object reference
getters) are left out on purpose.
