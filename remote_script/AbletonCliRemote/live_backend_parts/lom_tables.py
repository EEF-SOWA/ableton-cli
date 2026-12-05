"""Whitelists for lom_get/lom_set/lom_call: which Live properties and methods are reachable.

Names come from Live 12.4.6's API (see docs/live-api-coverage.md).
"""

from __future__ import annotations

from dataclasses import dataclass

_MAX_COLOR = 0xFFFFFF


@dataclass(frozen=True)
class Prop:
    #: bool | int | float | rgb | enum | str | list | object, and for method arguments also
    #: int_list | float_list | any | parameter (index into the target device's parameters)
    #: | clip_slot ([track, slot]).
    kind: str
    low: float | None = None
    high: float | None = None
    #: Enum names in Live's value order; the value is looked up on the Live class first.
    names: tuple[str, ...] = ()
    #: "Module.Class" of the Live enum, e.g. "Clip.LaunchMode".
    enum: str = ""
    #: The attribute is a DeviceParameter; its .value is read and written.
    parameter: bool = False
    #: Live records a change of it as an undo step.
    undo: bool = True
    read_only: bool = False
    #: Attribute of the target that owns the property, e.g. "view", "sample" or "mixer_device".
    holder: str = ""


@dataclass(frozen=True)
class Method:
    params: tuple[Prop, ...] = ()
    #: Attribute of the target that owns the method, e.g. "view" or "sample".
    holder: str = ""
    #: A Live.Conversions function, called as fn(song, target, *args); fn(song, *args) for song.
    conversion: bool = False
    #: How many trailing params may be omitted.
    optional: int = 0
    #: Changes nothing in Live, so `lom query` and --read-only may run it.
    read_only: bool = False


#: Kinds that reuse another kind's tables.
KIND_TABLES = {"arrangement_clip": "clip", "return_track": "track", "master_track": "track"}


_SONG_QUANTIZATION = (
    "q_no_q",
    "q_8_bars",
    "q_4_bars",
    "q_2_bars",
    "q_bar",
    "q_half",
    "q_half_triplet",
    "q_quarter",
    "q_quarter_triplet",
    "q_eight",
    "q_eight_triplet",
    "q_sixtenth",
    "q_sixtenth_triplet",
    "q_thirtytwoth",
)
_RECORDING_QUANTIZATION = (
    "rec_q_no_q",
    "rec_q_quarter",
    "rec_q_eight",
    "rec_q_eight_triplet",
    "rec_q_eight_eight_triplet",
    "rec_q_sixtenth",
    "rec_q_sixtenth_triplet",
    "rec_q_sixtenth_sixtenth_triplet",
    "rec_q_thirtysecond",
)
_CLIP_QUANTIZATION = (
    "q_global",
    "q_none",
    "q_8_bars",
    "q_4_bars",
    "q_2_bars",
    "q_bar",
    "q_half",
    "q_half_triplet",
    "q_quarter",
    "q_quarter_triplet",
    "q_eighth",
    "q_eighth_triplet",
    "q_sixteenth",
    "q_sixteenth_triplet",
    "q_thirtysecond",
)
_SIGNATURE = Prop("int", 1, 99)
_DENOMINATOR = Prop("int", 1, 16)
_RO_BOOL = Prop("bool", read_only=True)
_RO_INT = Prop("int", read_only=True)
_RO_FLOAT = Prop("float", read_only=True)
_RO_STR = Prop("str", read_only=True)
_RO_LIST = Prop("list", read_only=True)
_CHOICE = Prop("int", 0, None)
_GRID_QUANTIZATION = (
    "no_grid",
    "g_8_bars",
    "g_4_bars",
    "g_2_bars",
    "g_bar",
    "g_half",
    "g_quarter",
    "g_eighth",
    "g_sixteenth",
    "g_thirtysecond",
)
#: Device choosers read as <name>_index plus the entry names in <name>_list.
_INDEXED_CHOOSERS = (
    # Drift
    "voice_mode",
    "voice_count",
    "mod_matrix_shape_source",
    "mod_matrix_lfo_source",
    "mod_matrix_filter_source_1",
    "mod_matrix_filter_source_2",
    "mod_matrix_pitch_source_1",
    "mod_matrix_pitch_source_2",
    "mod_matrix_source_1",
    "mod_matrix_source_2",
    "mod_matrix_source_3",
    "mod_matrix_target_1",
    "mod_matrix_target_2",
    "mod_matrix_target_3",
    # Roar, Shifter, Hybrid Reverb
    "routing_mode",
    "pitch_mode",
    "ir_category",
    "ir_file",
)
#: Device choosers read as <name> plus the entry names in <name>_list.
_PLAIN_CHOOSERS = (
    # Spectral Resonator
    "frequency_dial_mode",
    "midi_gate",
    "mod_mode",
    "mono_poly",
    # CC Control
    "custom_bool_target",
    *(f"custom_float_target_{index}" for index in range(12)),
)

PROPS: dict[str, dict[str, Prop]] = {
    "song": {
        "signature_numerator": _SIGNATURE,
        "signature_denominator": _DENOMINATOR,
        # Live 12.4.6 does not record loop brace changes as undo steps (checked in Live).
        "loop": Prop("bool", undo=False),
        "loop_start": Prop("float", 0.0, None, undo=False),
        "loop_length": Prop("float", 0.0625, None, undo=False),
        "clip_trigger_quantization": Prop(
            "enum", names=_SONG_QUANTIZATION, enum="Song.Quantization"
        ),
        "midi_recording_quantization": Prop(
            "enum", names=_RECORDING_QUANTIZATION, enum="Song.RecordingQuantization"
        ),
        "swing_amount": Prop("float", 0.0, 1.0),
        "groove_amount": Prop("float", 0.0, 1.31),
        "exclusive_arm": Prop("bool", undo=False),
        "exclusive_solo": Prop("bool", undo=False),
        "select_on_launch": Prop("bool", undo=False),
        "back_to_arranger": Prop("bool", undo=False),
        "is_ableton_link_enabled": Prop("bool", undo=False),
        "is_ableton_link_start_stop_sync_enabled": Prop("bool", undo=False),
        "session_automation_record": Prop("bool", undo=False),
        "tempo_follower_enabled": Prop("bool", undo=False),
        "re_enable_automation_enabled": _RO_BOOL,
        "can_jump_to_next_cue": _RO_BOOL,
        "can_jump_to_prev_cue": _RO_BOOL,
        "session_record_status": Prop(
            "enum",
            names=("off", "transition", "on"),
            enum="Song.SessionRecordStatus",
            read_only=True,
        ),
        "last_event_time": _RO_FLOAT,
        "draw_mode": Prop("bool", undo=False, holder="view"),
        "can_undo": _RO_BOOL,
        "can_redo": _RO_BOOL,
        "is_counting_in": _RO_BOOL,
        # Momentary nudge buttons: set true, then false.
        "nudge_up": Prop("bool", undo=False),
        "nudge_down": Prop("bool", undo=False),
        "file_path": _RO_STR,
        "start_time": _RO_FLOAT,
        "visible_tracks": _RO_LIST,
        "cue_points": _RO_LIST,
        "grooves": Prop("list", read_only=True, holder="groove_pool"),
        **{
            name: Prop("object", read_only=True, holder="view")
            for name in (
                "selected_track",
                "selected_scene",
                "selected_parameter",
                "selected_chain",
                "detail_clip",
                "highlighted_clip_slot",
                "mod_mapping_device",
                "mod_mapping_parameter",
            )
        },
    },
    "track": {
        "name": Prop("str"),
        "color": Prop("rgb"),
        "fold_state": Prop("bool"),
        "current_monitoring_state": Prop("enum", names=("in", "auto", "off")),
        "is_foldable": Prop("bool", read_only=True),
        "is_grouped": Prop("bool", read_only=True),
        "is_frozen": Prop("bool", read_only=True),
        # Per-track Back to Arrangement; setting false returns the track to arrangement playback.
        "back_to_arranger": Prop("bool", undo=False),
        "playing_slot_index": Prop("int", read_only=True),
        "implicit_arm": _RO_BOOL,
        "is_visible": _RO_BOOL,
        "is_part_of_selection": _RO_BOOL,
        "can_be_frozen": _RO_BOOL,
        "muted_via_solo": _RO_BOOL,
        "fired_slot_index": _RO_INT,
        "take_lanes": _RO_LIST,
        "input_meter_left": _RO_FLOAT,
        "input_meter_right": _RO_FLOAT,
        "output_meter_left": _RO_FLOAT,
        "output_meter_right": _RO_FLOAT,
        "is_collapsed": Prop("bool", undo=False, holder="view"),
        "device_insert_mode": Prop(
            "enum",
            names=("default", "selected_left", "selected_right"),
            enum="Track.DeviceInsertMode",
            undo=False,
            holder="view",
        ),
        "performance_impact": _RO_FLOAT,
        "input_meter_level": _RO_FLOAT,
        "output_meter_level": _RO_FLOAT,
        "panning_mode": Prop("enum", names=("stereo", "split_stereo"), holder="mixer_device"),
        "crossfade_assign": Prop("enum", names=("a", "none", "b"), holder="mixer_device"),
    },
    "clip": {
        "name": Prop("str"),
        "color": Prop("rgb"),
        "launch_mode": Prop(
            "enum", names=("trigger", "gate", "toggle", "repeat"), enum="Clip.LaunchMode"
        ),
        "launch_quantization": Prop(
            "enum", names=_CLIP_QUANTIZATION, enum="Clip.ClipLaunchQuantization"
        ),
        "legato": Prop("bool"),
        "velocity_amount": Prop("float", 0.0, 1.0),
        "pitch_fine": Prop("float", -50.0, 49.0),
        "ram_mode": Prop("bool"),
        "signature_numerator": _SIGNATURE,
        "signature_denominator": _DENOMINATOR,
        "is_session_clip": _RO_BOOL,
        "is_arrangement_clip": _RO_BOOL,
        "is_take_lane_clip": _RO_BOOL,
        "is_triggered": _RO_BOOL,
        "is_overdubbing": _RO_BOOL,
        "will_record_on_start": _RO_BOOL,
        "has_envelopes": _RO_BOOL,
        # Audio clips only; Live refuses the read on a MIDI clip.
        "file_path": _RO_STR,
        "sample_length": _RO_INT,
        "grid_quantization": Prop(
            "enum",
            names=_GRID_QUANTIZATION,
            enum="Clip.GridQuantization",
            undo=False,
            holder="view",
        ),
        "grid_is_triplet": Prop("bool", undo=False, holder="view"),
    },
    "scene": {
        "name": Prop("str"),
        "color": Prop("rgb"),
        "tempo": Prop("float", 20.0, 999.0),
        "tempo_enabled": Prop("bool"),
        "time_signature_numerator": _SIGNATURE,
        "time_signature_denominator": _DENOMINATOR,
        "time_signature_enabled": Prop("bool"),
        "is_empty": Prop("bool", read_only=True),
        "is_triggered": _RO_BOOL,
    },
    "chain": {
        "name": Prop("str"),
        "color": Prop("rgb"),
        "mute": Prop("bool"),
        "solo": Prop("bool"),
        "volume": Prop("float", 0.0, 1.0, parameter=True, holder="mixer_device"),
        "panning": Prop("float", -1.0, 1.0, parameter=True, holder="mixer_device"),
        "chain_activator": Prop("bool", parameter=True, holder="mixer_device"),
        "color_index": Prop("int", 0, 69),
        "is_auto_colored": Prop("bool"),
        "muted_via_solo": _RO_BOOL,
        # Drum Rack chains only.
        "out_note": Prop("int", 0, 127),
        "choke_group": Prop("int", 0, 16),
    },
    "drum_pad": {
        "name": Prop("str", read_only=True),
        "note": _RO_INT,
        "mute": Prop("bool"),
        "solo": Prop("bool"),
    },
    "simpler": {
        "playback_mode": Prop(
            "enum",
            names=("classic", "one_shot", "slicing"),
            enum="SimplerDevice.PlaybackMode",
        ),
        "retrigger": Prop("bool"),
        "slicing_playback_mode": Prop(
            "enum",
            names=("mono", "poly", "thru"),
            enum="SimplerDevice.SlicingPlaybackMode",
        ),
        "pad_slicing": Prop("bool"),
        "voices": Prop("int", 1, None),
        "pitch_bend_range": Prop("int", 0, None),
        "note_pitch_bend_range": Prop("int", 0, None),
        "multi_sample_mode": _RO_BOOL,
        "playing_position_enabled": _RO_BOOL,
        "can_warp_as": _RO_BOOL,
        "can_warp_half": _RO_BOOL,
        "can_warp_double": _RO_BOOL,
        "slicing_sensitivity": Prop("float", 0.0, 1.0, holder="sample"),
        "slicing_style": Prop(
            "enum", names=("transient", "beat", "region", "manual"), holder="sample"
        ),
        "slicing_beat_division": Prop("int", 0, 10, holder="sample"),
        "slicing_region_count": Prop("int", 1, None, holder="sample"),
        "slices": Prop("list", read_only=True, holder="sample"),
        "beats_granulation_resolution": Prop("int", 0, 6, holder="sample"),
        "beats_transient_loop_mode": Prop(
            "enum", names=("off", "forward", "back_and_forth"), holder="sample"
        ),
        "beats_transient_envelope": Prop("float", 0.0, 100.0, holder="sample"),
        "tones_grain_size": Prop("float", holder="sample"),
        "texture_grain_size": Prop("float", holder="sample"),
        "texture_flux": Prop("float", holder="sample"),
        "complex_pro_formants": Prop("float", holder="sample"),
        "complex_pro_envelope": Prop("float", holder="sample"),
        "file_path": Prop("str", read_only=True, holder="sample"),
        "length": Prop("int", read_only=True, holder="sample"),
        "sample_rate": Prop("float", read_only=True, holder="sample"),
        "gain": Prop("float", 0.0, 1.0, holder="sample"),
        "warping": Prop("bool", holder="sample"),
        "warp_mode": Prop(
            "enum",
            names=("beats", "tones", "texture", "repitch", "complex", "rex", "complex_pro"),
            holder="sample",
        ),
        "start_marker": Prop("int", 0, None, holder="sample"),
        "end_marker": Prop("int", 0, None, holder="sample"),
        "selected_slice": Prop("int", 0, None, undo=False, holder="view"),
        "playing_position": _RO_FLOAT,
        "gain_display_string": Prop("str", read_only=True, holder="sample"),
        **{
            name: Prop("int", read_only=True, holder="view")
            for name in (
                "sample_start",
                "sample_end",
                "sample_loop_start",
                "sample_loop_end",
                "sample_loop_fade",
                "sample_env_fade_in",
                "sample_env_fade_out",
            )
        },
    },
    # Any device. Each device type answers only its own properties; the rest are skipped.
    "device": {
        "is_collapsed": Prop("bool", undo=False, holder="view"),
        "can_compare_ab": _RO_BOOL,
        "is_using_compare_preset_b": _RO_BOOL,
        # Racks
        "can_show_chains": _RO_BOOL,
        "is_showing_chains": Prop("bool", undo=False),
        "has_drum_pads": _RO_BOOL,
        "has_macro_mappings": _RO_BOOL,
        "macros_mapped": _RO_LIST,
        "visible_macro_count": _RO_INT,
        "is_showing_chain_devices": Prop("bool", undo=False, holder="view"),
        "drum_pads_scroll_position": Prop("int", 0, 31, undo=False, holder="view"),
        # Looper
        "overdub_after_record": Prop("bool"),
        "record_length_index": _CHOICE,
        "record_length_list": _RO_LIST,
        # EQ Eight
        "global_mode": Prop("enum", names=("stereo", "left_right", "mid_side")),
        "edit_mode": Prop("int", 0, 1),
        "oversample": Prop("bool"),
        # Any device
        "class_name": _RO_STR,
        "class_display_name": _RO_STR,
        "type": Prop(
            "enum",
            names=("undefined", "instrument", "audio_effect", "midi_effect"),
            enum="Device.DeviceType",
            read_only=True,
        ),
        "can_have_chains": _RO_BOOL,
        "can_have_drum_pads": _RO_BOOL,
        "latency_in_samples": _RO_INT,
        "latency_in_ms": _RO_FLOAT,
        # Racks
        "chain_selector": Prop("float", parameter=True),
        "selected_chain": Prop("object", read_only=True, holder="view"),
        "selected_drum_pad": Prop("object", read_only=True, holder="view"),
        "visible_drum_pads": _RO_LIST,
        # Max for Live
        "audio_inputs": _RO_LIST,
        "audio_outputs": _RO_LIST,
        "midi_inputs": _RO_LIST,
        "midi_outputs": _RO_LIST,
        "return_chains": _RO_LIST,
        # Looper
        "loop_length": _RO_FLOAT,
        "tempo": _RO_FLOAT,
        "selected_band": Prop("int", 0, 7, undo=False, holder="view"),
        # Plug-ins
        "is_editor_open": _RO_BOOL,
        # Drift
        "pitch_bend_range": Prop("int", 0, None),
        # Meld
        "selected_engine": _CHOICE,
        "unison_voices": _CHOICE,
        "poly_voices": _CHOICE,
        # Roar
        "env_listen": Prop("bool"),
        # Hybrid Reverb
        "ir_time_shaping_on": Prop("bool"),
        "ir_attack_time": Prop("float"),
        "ir_decay_time": Prop("float"),
        "ir_size_factor": Prop("float"),
        # Wavetable
        "oscillator_1_effect_mode": _CHOICE,
        "oscillator_2_effect_mode": _CHOICE,
        "oscillator_1_wavetable_category": _CHOICE,
        "oscillator_2_wavetable_category": _CHOICE,
        "oscillator_1_wavetable_index": _CHOICE,
        "oscillator_2_wavetable_index": _CHOICE,
        "oscillator_wavetable_categories": _RO_LIST,
        "oscillator_1_wavetables": _RO_LIST,
        "oscillator_2_wavetables": _RO_LIST,
        "unison_mode": _CHOICE,
        "unison_voice_count": _CHOICE,
        "filter_routing": _CHOICE,
        "visible_modulation_target_names": _RO_LIST,
        # Spectral Resonator
        "polyphony": _CHOICE,
        **{f"{name}_index": _CHOICE for name in _INDEXED_CHOOSERS},
        **{f"{name}_list": _RO_LIST for name in _INDEXED_CHOOSERS},
        **{name: _CHOICE for name in _PLAIN_CHOOSERS},
        **{f"{name}_list": _RO_LIST for name in _PLAIN_CHOOSERS},
    },
    "application": {
        "average_process_usage": _RO_FLOAT,
        "peak_process_usage": _RO_FLOAT,
        "open_dialog_count": _RO_INT,
        "current_dialog_message": _RO_STR,
        "current_dialog_button_count": _RO_INT,
        "number_of_push_apps_running": _RO_INT,
        "unavailable_features": _RO_LIST,
        "focused_document_view": Prop("str", read_only=True, holder="view"),
        "browse_mode": Prop("bool", read_only=True, holder="view"),
    },
    "parameter": {
        "name": _RO_STR,
        "original_name": _RO_STR,
        "value": Prop("float"),
        "min": _RO_FLOAT,
        "max": _RO_FLOAT,
        "default_value": _RO_FLOAT,
        "is_enabled": _RO_BOOL,
        "is_quantized": _RO_BOOL,
        "state": Prop("enum", names=("enabled", "irrelevant", "disabled"), read_only=True),
        "automation_state": Prop("enum", names=("none", "playing", "overridden"), read_only=True),
        "value_items": _RO_LIST,
        "short_value_items": _RO_LIST,
        "display_value": _RO_STR,
    },
    "clip_slot": {
        "has_clip": _RO_BOOL,
        "has_stop_button": Prop("bool"),
        "is_group_slot": _RO_BOOL,
        "controls_other_clips": _RO_BOOL,
        "is_playing": _RO_BOOL,
        "is_recording": _RO_BOOL,
        "is_triggered": _RO_BOOL,
        "will_record_on_start": _RO_BOOL,
        "playing_status": _RO_INT,
        "color": Prop("rgb", read_only=True),
    },
    "take_lane": {
        "name": Prop("str"),
        "arrangement_clips": _RO_LIST,
    },
    "groove": {
        "name": Prop("str"),
        "base": Prop(
            "enum",
            names=(
                "q_quarter",
                "q_eighth",
                "q_eighth_triplet",
                "q_sixteenth",
                "q_sixteenth_triplet",
                "q_thirtysecond",
            ),
            enum="Groove.Base",
        ),
        "quantization_amount": Prop("float", 0.0, 100.0),
        "timing_amount": Prop("float", 0.0, 100.0),
        "random_amount": Prop("float", 0.0, 100.0),
        "velocity_amount": Prop("float", -100.0, 100.0),
    },
    "cue_point": {
        "name": Prop("str"),
        "time": _RO_FLOAT,
    },
    "envelope": {},
    "browser": {"hotswap_target": Prop("object", read_only=True)},
    "tuning_system": {
        "name": _RO_STR,
        "pseudo_octave_in_cents": _RO_FLOAT,
        "number_of_notes_in_pseudo_octave": _RO_INT,
        "lowest_note": Prop("object", read_only=True),
        "highest_note": Prop("object", read_only=True),
        "reference_pitch": Prop("object", read_only=True),
        "note_tunings": Prop("float_list"),
    },
}

_BEATS = Prop("float")
_TIME = Prop("float", 0.0, None)
#: Slice positions are sample frames; Live's C++ signature takes an int.
_FRAME = Prop("int", 0, None)
_INDEX = Prop("int", 0, None)
_PAD = Prop("int", 0, 127)
_NO_ARGS = Method()
_VIEW = Method(holder="view")
_SAMPLE = Method(holder="sample")
_CONVERSION = Method(conversion=True)
_QUERY = Method(read_only=True)
_IDS = Prop("int_list", 0, None)
_RECORDING_GRID = Prop("enum", names=_RECORDING_QUANTIZATION, enum="Song.RecordingQuantization")
_NAV_DIRECTION = Prop(
    "enum", names=("up", "down", "left", "right"), enum="Application.View.NavDirection"
)
_STR = Prop("str")

METHODS: dict[str, dict[str, Method]] = {
    "song": {
        "get_current_beats_song_time": _QUERY,
        "get_beats_loop_start": _QUERY,
        "get_beats_loop_length": _QUERY,
        "get_current_smpte_song_time": Method(
            (
                Prop(
                    "enum",
                    names=(
                        "ms_time",
                        "smpte_24",
                        "smpte_25",
                        "smpte_29",
                        "smpte_30",
                        "smpte_30_drop",
                    ),
                    enum="Song.TimeFormat",
                ),
            ),
            read_only=True,
        ),
        "is_cue_point_selected": _QUERY,
        "get_data": Method((_STR, Prop("any")), read_only=True),
        "set_data": Method((_STR, Prop("any"))),
        "jump_to_next_cue": _NO_ARGS,
        "jump_to_prev_cue": _NO_ARGS,
        "play_selection": _NO_ARGS,
        "continue_playing": _NO_ARGS,
        "trigger_session_record": _NO_ARGS,
        "force_link_beat_time": _NO_ARGS,
        "scrub_by": Method((_BEATS,)),
        "sync_parameter_changes": _NO_ARGS,
        "move_devices_on_track_to_new_drum_rack_pad": Method((_INDEX,), conversion=True),
    },
    "track": {
        "create_take_lane": _NO_ARGS,
        "jump_in_running_session_clip": Method((_BEATS,)),
        "duplicate_clip_slot": Method((_INDEX,)),
        "select_instrument": _VIEW,
        "get_data": Method((_STR, Prop("any")), read_only=True),
        "set_data": Method((_STR, Prop("any"))),
    },
    "scene": {
        "fire_as_selected": _NO_ARGS,
        "set_fire_button_state": Method((Prop("bool"),)),
    },
    "clip": {
        "select_all_notes": _NO_ARGS,
        "deselect_all_notes": _NO_ARGS,
        "scrub": Method((_TIME,)),
        "stop_scrub": _NO_ARGS,
        "move_playing_pos": Method((_BEATS,)),
        "show_loop": _VIEW,
        "show_envelope": _VIEW,
        "hide_envelope": _VIEW,
        "is_convertible_to_midi": Method(conversion=True, read_only=True),
        "audio_to_midi_clip": Method(
            (
                Prop(
                    "enum",
                    names=("harmony_to_midi", "melody_to_midi", "drums_to_midi"),
                    enum="Conversions.AudioToMidiType",
                ),
            ),
            conversion=True,
        ),
        "create_midi_track_with_simpler": _CONVERSION,
        "create_drum_rack_from_audio_clip": _CONVERSION,
        "set_fire_button_state": Method((Prop("bool"),)),
        "quantize": Method((_RECORDING_GRID, Prop("float", 0.0, 1.0))),
        "quantize_pitch": Method((_PAD, _RECORDING_GRID, Prop("float", 0.0, 1.0))),
        "note_number_to_name": Method((_PAD,), read_only=True),
        # Notes by ID; each note reads as {note_id, pitch, start_time, duration, velocity, ...}.
        "get_all_notes_extended": _QUERY,
        "get_selected_notes_extended": _QUERY,
        "get_notes_by_id": Method((_IDS,), read_only=True),
        "select_notes_by_id": Method((_IDS,)),
        "duplicate_notes_by_id": Method((_IDS, _TIME, Prop("int", -127, 127)), optional=2),
        "duplicate_region": Method(
            (_TIME, Prop("float", 0.0, None), _TIME, Prop("int", -1, 127), Prop("int", -127, 127)),
            optional=2,
        ),
        "select_envelope_parameter": Method((Prop("device_parameter"),), holder="view"),
        "sample_to_beat_time": Method((_TIME,), read_only=True),
        "beat_to_sample_time": Method((_TIME,), read_only=True),
        "seconds_to_sample_time": Method((_TIME,), read_only=True),
    },
    "chain": {
        "duplicate_device": Method((_INDEX,)),
        "insert_device": Method((_STR, Prop("int", -1, None)), optional=1),
    },
    "drum_pad": {
        "delete_all_chains": _NO_ARGS,
        "create_midi_track_from_drum_pad": _CONVERSION,
    },
    "simpler": {
        "crop": _NO_ARGS,
        "reverse": _NO_ARGS,
        "warp_as": Method((Prop("float", 0.0, None),)),
        "warp_half": _NO_ARGS,
        "warp_double": _NO_ARGS,
        "guess_playback_length": _NO_ARGS,
        "sliced_simpler_to_drum_rack": _CONVERSION,
        "insert_slice": Method((_FRAME,), holder="sample"),
        "remove_slice": Method((_FRAME,), holder="sample"),
        "move_slice": Method((_FRAME, _FRAME), holder="sample"),
        "clear_slices": _SAMPLE,
        "reset_slices": _SAMPLE,
        "sample_to_beat_time": Method((_FRAME,), holder="sample", read_only=True),
        "beat_to_sample_time": Method((_TIME,), holder="sample", read_only=True),
        "replace_sample": Method((_STR,)),
    },
    "device": {
        "save_preset_to_compare_ab_slot": _NO_ARGS,
        # Racks
        "add_macro": _NO_ARGS,
        "remove_macro": _NO_ARGS,
        "recall_last_used_variation": _NO_ARGS,
        "copy_pad": Method((_PAD, _PAD)),
        # Looper
        "record": _NO_ARGS,
        "overdub": _NO_ARGS,
        "play": _NO_ARGS,
        "stop": _NO_ARGS,
        "clear": _NO_ARGS,
        "undo": _NO_ARGS,
        "double_speed": _NO_ARGS,
        "half_speed": _NO_ARGS,
        "double_length": _NO_ARGS,
        "half_length": _NO_ARGS,
        "export_to_clip_slot": Method((Prop("clip_slot"),)),
        # Wavetable
        "is_parameter_modulatable": Method((Prop("parameter"),), read_only=True),
        "add_parameter_to_modulation_matrix": Method((Prop("parameter"),)),
        "get_modulation_target_parameter_name": Method((_INDEX,), read_only=True),
        "get_modulation_value": Method((_INDEX, _INDEX), read_only=True),
        "set_modulation_value": Method((_INDEX, _INDEX, Prop("float"))),
        # Max for Live
        "get_bank_count": _QUERY,
        "get_bank_name": Method((_INDEX,), read_only=True),
        "get_bank_parameters": Method((_INDEX,), read_only=True),
        "get_value_item_icons": Method((Prop("parameter"),), read_only=True),
        # Plug-ins
        "get_parameter_names": Method((_INDEX, _INDEX), read_only=True),
        # CC Control
        "resend": _NO_ARGS,
    },
    "parameter": {
        "begin_gesture": _NO_ARGS,
        "end_gesture": _NO_ARGS,
        "re_enable_automation": _NO_ARGS,
        "str_for_value": Method((Prop("float"),), read_only=True),
    },
    "clip_slot": {
        "fire": Method((Prop("float", 0.0, None), _INDEX, Prop("bool")), optional=3),
        "set_fire_button_state": Method((Prop("bool"),)),
        "stop": _NO_ARGS,
        "duplicate_clip_to": Method((Prop("clip_slot"),)),
    },
    "take_lane": {
        "create_midi_clip": Method((_TIME, Prop("float", 0.0, None))),
        "create_audio_clip": Method((_STR, _TIME)),
    },
    "groove": {},
    "envelope": {
        "value_at_time": Method((_TIME,), read_only=True),
        "events_in_range": Method((_TIME, _TIME), read_only=True),
        "create_event": Method((_TIME, Prop("float"))),
        "insert_step": Method((_TIME, Prop("float", 0.0, None), Prop("float"))),
        "delete_events_in_range": Method((_TIME, _TIME)),
    },
    "browser": {
        "preview_item": Method((Prop("browser_item"),)),
        "stop_preview": _NO_ARGS,
        "full_refresh": _NO_ARGS,
        "relation_to_hotswap_target": Method((Prop("browser_item"),), read_only=True),
    },
    "cue_point": {"jump": _NO_ARGS},
    "tuning_system": {},
    "application": {
        "press_current_dialog_button": Method((_INDEX,)),
        "get_version_string": _QUERY,
        "get_major_version": _QUERY,
        "get_minor_version": _QUERY,
        "get_bugfix_version": _QUERY,
        "get_variant": _QUERY,
        "get_build_id": _QUERY,
        "available_main_views": Method(holder="view", read_only=True),
        "is_view_visible": Method((_STR,), holder="view", read_only=True),
        "show_view": Method((_STR,), holder="view"),
        "hide_view": Method((_STR,), holder="view"),
        "focus_view": Method((_STR,), holder="view"),
        "toggle_browse": _VIEW,
        "scroll_view": Method((_NAV_DIRECTION, _STR, Prop("bool")), holder="view"),
        "zoom_view": Method((_NAV_DIRECTION, _STR, Prop("bool")), holder="view"),
    },
}
