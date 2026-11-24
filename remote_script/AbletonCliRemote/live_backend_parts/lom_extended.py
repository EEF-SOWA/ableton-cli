"""Live Object Model reach beyond the original commands: whitelisted properties through
``lom_get``/``lom_set``, whitelisted methods through ``lom_call``, plus the LOM methods
(duplicate, crop, chains, variations, selection, views, recording) as commands of their own.

Property names and enum names come from ``dir()`` of Live 12.4.6's API classes and from the
docstrings registered in the Live binary (see docs/live-api-coverage.md). Live has no API for
group creation, track moves, follow actions or chain deletion.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from .base import _invalid_argument, _not_supported_by_live_api

_MAX_COLOR = 0xFFFFFF


@dataclass(frozen=True)
class Prop:
    kind: str  # bool | int | float | rgb | enum | str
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
    },
    "track": {
        "name": Prop("str"),
        "color": Prop("rgb"),
        "fold_state": Prop("bool"),
        "current_monitoring_state": Prop("enum", names=("in", "auto", "off")),
        "is_foldable": Prop("bool", read_only=True),
        "is_grouped": Prop("bool", read_only=True),
        "is_frozen": Prop("bool", read_only=True),
        "playing_slot_index": Prop("int", read_only=True),
        "implicit_arm": _RO_BOOL,
        "is_visible": _RO_BOOL,
        "is_part_of_selection": _RO_BOOL,
        "can_be_frozen": _RO_BOOL,
        "muted_via_solo": _RO_BOOL,
        "fired_slot_index": _RO_INT,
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

METHODS: dict[str, dict[str, Method]] = {
    "song": {
        "jump_to_next_cue": _NO_ARGS,
        "jump_to_prev_cue": _NO_ARGS,
        "play_selection": _NO_ARGS,
        "trigger_session_record": _NO_ARGS,
        "force_link_beat_time": _NO_ARGS,
        "scrub_by": Method((_BEATS,)),
        "move_devices_on_track_to_new_drum_rack_pad": Method((_INDEX,), conversion=True),
    },
    "track": {
        "create_take_lane": _NO_ARGS,
        "jump_in_running_session_clip": Method((_BEATS,)),
        "duplicate_clip_slot": Method((_INDEX,)),
    },
    "scene": {"fire_as_selected": _NO_ARGS},
    "clip": {
        "select_all_notes": _NO_ARGS,
        "deselect_all_notes": _NO_ARGS,
        "scrub": Method((_TIME,)),
        "stop_scrub": _NO_ARGS,
        "move_playing_pos": Method((_BEATS,)),
        "show_loop": _VIEW,
        "show_envelope": _VIEW,
        "hide_envelope": _VIEW,
        "is_convertible_to_midi": _CONVERSION,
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
    },
    "chain": {"duplicate_device": Method((_INDEX,))},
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
    },
    "application": {
        "press_current_dialog_button": Method((_INDEX,)),
        "get_version_string": _NO_ARGS,
        "get_major_version": _NO_ARGS,
        "get_minor_version": _NO_ARGS,
        "get_bugfix_version": _NO_ARGS,
        "get_variant": _NO_ARGS,
        "get_build_id": _NO_ARGS,
    },
}

#: Application.View names for view_show.
_VIEWS = {
    "session": ("focus", "Session"),
    "arranger": ("focus", "Arranger"),
    "browser": ("show", "Browser"),
    "detail": ("show", "Detail"),
    "detail_clip": ("show", "Detail/Clip"),
    "detail_device": ("show", "Detail/DeviceChain"),
}

_RECORD_FLAGS = ("session_record", "arrangement_overdub", "punch_in", "punch_out")


def _live_attr(path: str) -> Any:
    """Live.<path>, e.g. "Clip.LaunchMode"; None outside Live or when this Live lacks it."""
    try:
        import Live  # type: ignore[import-not-found]
    except ImportError:
        return None
    found: Any = Live
    for part in path.split("."):
        found = getattr(found, part, None)
    return found


def _enum_values(prop: Prop) -> dict[str, int]:
    """Name -> Live value. Read from Live's enum class when running inside Live."""
    enum_class = _live_attr(prop.enum) if prop.enum else None
    if enum_class is None or not all(hasattr(enum_class, name) for name in prop.names):
        return {name: index for index, name in enumerate(prop.names)}
    return {name: int(getattr(enum_class, name)) for name in prop.names}


def _check_number(name: str, prop: Prop, value: Any) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise _invalid_argument(message=f"{name} must be a number", hint="Pass a number.")
    if (prop.low is not None and value < prop.low) or (prop.high is not None and value > prop.high):
        raise _invalid_argument(
            message=f"{name} must be within {prop.low}..{prop.high}, got {value}",
            hint="Pass a value inside the range.",
        )
    return float(value)


def _to_live(name: str, prop: Prop, value: Any) -> Any:
    if prop.kind == "bool":
        if not isinstance(value, bool):
            raise _invalid_argument(message=f"{name} must be true or false", hint="Pass a bool.")
        return value
    if prop.kind == "str":
        if not isinstance(value, str):
            raise _invalid_argument(message=f"{name} must be a string", hint="Pass text.")
        return value
    if prop.kind == "rgb":
        if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= _MAX_COLOR:
            raise _invalid_argument(
                message=f"{name} must be a 24-bit RGB integer",
                hint="Pass a value such as 16711680 for red.",
            )
        return value
    if prop.kind == "enum":
        values = _enum_values(prop)
        if value not in values:
            raise _invalid_argument(
                message=f"{name} must be one of {', '.join(prop.names)}",
                hint="Pass one of the listed names.",
            )
        return values[value]
    number = _check_number(name, prop, value)
    if prop.kind == "int":
        if number != int(number):
            raise _invalid_argument(message=f"{name} must be a whole number", hint="Pass an int.")
        return int(number)
    return number


def _from_live(prop: Prop, raw: Any) -> Any:
    if prop.kind == "enum":
        by_value = {v: k for k, v in _enum_values(prop).items()}
        return by_value.get(int(raw), int(raw))
    if prop.kind == "bool":
        return bool(raw)
    if prop.kind in ("int", "rgb"):
        return int(raw)
    if prop.kind == "str":
        return str(raw)
    if prop.kind == "list":
        return [item if isinstance(item, (bool, int, float, str)) else str(item) for item in raw]
    return float(raw)


class LiveBackendLomExtendedMixin:
    # ---- generic whitelisted properties ----

    def _lom_target(self, target: dict[str, Any]) -> Any:
        kind = target["kind"]
        if kind == "song":
            return self._ctx._song()
        if kind == "application":
            return self._ctx._application()
        if kind == "track":
            return self._ctx._track_at(target["track"])
        if kind == "scene":
            return self._ctx._scene_at(target["scene"])
        if kind == "clip":
            return self._ctx.services.tracks_clips._require_session_clip(
                target["track"], target["clip"], action="changing it"
            )
        device = self._ctx._device_at(target["track"], target["device"])
        if kind == "device":
            return device
        if kind == "simpler":
            if not hasattr(device, "playback_mode"):
                raise _invalid_argument(message="Device is not a Simpler", hint="Target Simpler.")
            return device
        chains = self._ctx.services.device_racks._require_rack_device(device)
        if kind == "chain":
            chain_list = list(chains)
            index = target["chain"]
            if not 0 <= index < len(chain_list):
                raise _invalid_argument(
                    message=f"chain out of range: {index}", hint="See 'device chains list'."
                )
            return chain_list[index]
        pads = list(getattr(device, "drum_pads", []) or [])
        note = target["note"]
        if not pads or not 0 <= note < len(pads):
            raise _invalid_argument(
                message="Device has no drum pad for that note",
                hint="Target a Drum Rack, note 0..127.",
            )
        return pads[note]

    @staticmethod
    def _lom_holder(obj: Any, holder: str) -> Any:
        return getattr(obj, holder, None) if holder else obj

    def lom_get(self, target: dict[str, Any]) -> dict[str, Any]:
        kind = target["kind"]
        obj = self._lom_target(target)
        values: dict[str, Any] = {}
        for name, prop in PROPS[kind].items():
            holder = self._lom_holder(obj, prop.holder)
            try:
                raw = getattr(holder, name, None)
                if prop.parameter and raw is not None:
                    raw = getattr(raw, "value", None)
            except RuntimeError:
                # Live refuses some reads for this object: pitch on a MIDI clip, fold state
                # on a track that is not a group, drum pads on a rack that has none.
                continue
            if raw is not None:
                values[name] = _from_live(prop, raw)
        return {"target": target, "values": values}

    def lom_set(self, target: dict[str, Any], prop_name: str, value: Any) -> dict[str, Any]:
        kind = target["kind"]
        prop = PROPS[kind].get(prop_name)
        if prop is None or prop.read_only:
            writable = sorted(n for n, p in PROPS[kind].items() if not p.read_only)
            raise _invalid_argument(
                message=f"{kind} has no writable property '{prop_name}'",
                hint=f"Use one of: {', '.join(writable)}",
            )
        obj = self._lom_target(target)
        if kind == "track" and prop_name == "fold_state" and not getattr(obj, "is_foldable", False):
            raise _invalid_argument(
                message="Track is not a group track", hint="Fold a group track."
            )
        holder = self._lom_holder(obj, prop.holder)
        if holder is None or not hasattr(holder, prop_name):
            raise _not_supported_by_live_api(
                message=f"{kind}.{prop_name} is not available on this object in Live API",
                hint="Check the device type, or use a newer Live version.",
            )
        live_value = _to_live(prop_name, prop, value)
        try:
            if prop.parameter:
                getattr(holder, prop_name).value = float(live_value)
                now = getattr(holder, prop_name).value
            else:
                setattr(holder, prop_name, live_value)
                now = getattr(holder, prop_name)
        except RuntimeError as error:
            # Live refuses values the object's state does not allow, e.g. a one-chain Rack mixer.
            raise _invalid_argument(
                message=f"Live refused {kind}.{prop_name}: {error}",
                hint="Check the target's current state in Live and retry.",
            ) from error
        return {
            "target": target,
            "prop": prop_name,
            "value": _from_live(prop, now),
            "undo": prop.undo,
        }

    def lom_call(self, target: dict[str, Any], method_name: str, args: list[Any]) -> dict[str, Any]:
        kind = target["kind"]
        method = METHODS[kind].get(method_name)
        if method is None:
            raise _invalid_argument(
                message=f"{kind} has no callable method '{method_name}'",
                hint=f"Use one of: {', '.join(sorted(METHODS[kind]))}",
            )
        if len(args) != len(method.params):
            raise _invalid_argument(
                message=f"{method_name} takes {len(method.params)} argument(s), got {len(args)}",
                hint="Pass the arguments in order after the method name.",
            )
        live_args = []
        for position, (param, value) in enumerate(zip(method.params, args, strict=True), start=1):
            live_value = _to_live(f"{method_name} argument {position}", param, value)
            # Live functions take the enum member itself.
            enum_class = _live_attr(param.enum) if param.enum else None
            live_args.append(getattr(enum_class, value, live_value) if enum_class else live_value)
        obj = self._lom_target(target)
        if method.conversion:
            function = getattr(_live_attr("Conversions"), method_name, None)
            subject = () if kind == "song" else (obj,)
            call_args = (self._ctx._song(), *subject, *live_args)
        else:
            function = getattr(self._lom_holder(obj, method.holder), method_name, None)
            call_args = tuple(live_args)
        if not callable(function):
            raise _not_supported_by_live_api(
                message=f"{kind}.{method_name} is not available on this object in Live API",
                hint="Check the device type, or use a newer Live version.",
            )
        try:
            result = function(*call_args)
        except RuntimeError as error:
            # Live refuses calls the object's state does not allow, e.g. a Rack at its macro limit.
            raise _invalid_argument(
                message=f"Live refused {kind}.{method_name}: {error}",
                hint="Check the target's current state in Live and retry.",
            ) from error
        return {
            "target": target,
            "method": method_name,
            "args": args,
            "result": result if isinstance(result, (bool, int, float, str)) else None,
        }

    # ---- tracks, scenes, clips ----

    def _song_method(self, name: str) -> Any:
        method = getattr(self._ctx._song(), name, None)
        if not callable(method):
            raise _not_supported_by_live_api(
                message=f"Song.{name} is not available in Live API", hint="Use a newer Live."
            )
        return method

    def tracks_duplicate(self, track: int) -> dict[str, Any]:
        self._ctx._track_at(track)
        self._song_method("duplicate_track")(track)
        count = len(list(self._ctx._song().tracks))
        return {"track": track, "new_track": track + 1, "track_count": count}

    def scenes_duplicate(self, scene: int) -> dict[str, Any]:
        self._ctx._scene_at(scene)
        self._song_method("duplicate_scene")(scene)
        count = len(list(self._ctx._song().scenes))
        return {"scene": scene, "new_scene": scene + 1, "scene_count": count}

    def track_stop_clips(self, track: int) -> dict[str, Any]:
        self._ctx._track_at(track).stop_all_clips()
        return {"track": track, "stopped": True}

    def track_clip_to_arrangement(self, track: int, clip: int, time: float) -> dict[str, Any]:
        clip_obj = self._ctx.services.tracks_clips._require_session_clip(
            track, clip, action="copying it"
        )
        target = self._ctx._track_at(track)
        method = getattr(target, "duplicate_clip_to_arrangement", None)
        if not callable(method):
            raise _not_supported_by_live_api(
                message="Track.duplicate_clip_to_arrangement is not available",
                hint="Use Live 11 or later.",
            )
        method(clip_obj, float(time))
        return {"track": track, "clip": clip, "time": float(time)}

    def _clip_call(self, track: int, clip: int, name: str) -> dict[str, Any]:
        clip_obj = self._ctx.services.tracks_clips._require_session_clip(
            track, clip, action="editing it"
        )
        getattr(clip_obj, name)()
        return {
            "track": track,
            "clip": clip,
            "length": float(getattr(clip_obj, "length", 0.0)),
        }

    def clip_duplicate_loop(self, track: int, clip: int) -> dict[str, Any]:
        return self._clip_call(track, clip, "duplicate_loop")

    def clip_crop(self, track: int, clip: int) -> dict[str, Any]:
        return self._clip_call(track, clip, "crop")

    # ---- arrangement navigation ----

    def cue_jump(self, direction: str) -> dict[str, Any]:
        song = self._ctx._song()
        if direction not in ("next", "prev"):
            raise _invalid_argument(message="direction must be next or prev", hint="next|prev")
        if not getattr(song, f"can_jump_to_{direction}_cue", False):
            raise _invalid_argument(
                message=f"No {direction} locator from the playhead", hint="Add locators first."
            )
        getattr(song, f"jump_to_{direction}_cue")()
        return {"direction": direction, "time": float(song.current_song_time)}

    def song_jump_by(self, beats: float) -> dict[str, Any]:
        song = self._ctx._song()
        self._song_method("jump_by")(float(beats))
        return {"beats": float(beats), "time": float(song.current_song_time)}

    def song_reenable_automation(self) -> dict[str, Any]:
        self._song_method("re_enable_automation")()
        return {"reenabled": True}

    # ---- racks and parameters ----

    def chain_insert(self, track: Any, device: Any, index: int | None) -> dict[str, Any]:
        rack = self._ctx._device_at(track, device)
        chains = self._ctx.services.device_racks._require_rack_device(rack)
        if not callable(getattr(rack, "insert_chain", None)):
            raise _not_supported_by_live_api(
                message="RackDevice.insert_chain is not available", hint="Use Live 12.3 or later."
            )
        count = len(list(chains))
        if index is None:
            rack.insert_chain()
        else:
            if not 0 <= index <= count:
                raise _invalid_argument(
                    message=f"index must be 0..{count}", hint="Omit index to append."
                )
            rack.insert_chain(index)
        return {"device": device, "chain_count": len(list(rack.chains))}

    def rack_variation(
        self, track: Any, device: Any, action: str, index: int | None
    ) -> dict[str, Any]:
        rack = self._ctx._device_at(track, device)
        self._ctx.services.device_racks._require_rack_device(rack)
        if index is not None:
            count = int(getattr(rack, "variation_count", 0))
            if not 0 <= index < count:
                raise _invalid_argument(
                    message=f"variation index must be 0..{count - 1}",
                    hint="Store a variation first.",
                )
            rack.selected_variation_index = index
        methods = {
            "store": "store_variation",
            "recall": "recall_selected_variation",
            "delete": "delete_selected_variation",
        }
        if action not in methods:
            raise _invalid_argument(message="action must be store, recall or delete", hint="")
        if action != "store" and index is None:
            raise _invalid_argument(message=f"{action} needs an index", hint="Pass index.")
        getattr(rack, methods[action])()
        return {
            "device": device,
            "action": action,
            "variation_count": int(getattr(rack, "variation_count", 0)),
        }

    def rack_macros_randomize(self, track: Any, device: Any) -> dict[str, Any]:
        rack = self._ctx._device_at(track, device)
        self._ctx.services.device_racks._require_rack_device(rack)
        rack.randomize_macros()
        return {"device": device, "randomized": True}

    def device_parameter_reset(self, track: Any, device: Any, parameter: int) -> dict[str, Any]:
        param = self._ctx._parameter_at(track, device, parameter)
        default = getattr(param, "default_value", None)
        if default is None:
            raise _not_supported_by_live_api(
                message="Parameter has no default value", hint="Set it explicitly."
            )
        param.value = default
        return {"parameter": parameter, "name": str(param.name), "value": float(param.value)}

    # ---- selection and views (not undo steps) ----

    def view_select(
        self,
        track: Any | None,
        scene: int | None,
        clip: int | None,
        device: Any | None,
    ) -> dict[str, Any]:
        view = self._ctx._song().view
        selected: dict[str, Any] = {}
        if scene is not None:
            view.selected_scene = self._ctx._scene_at(scene)
            selected["scene"] = scene
        if track is not None:
            target = self._ctx._track_at(track)
            view.selected_track = target
            selected["track"] = self._ctx._track_field(track)
            if clip is not None:
                slot = self._ctx._clip_slot_at(track, clip)
                view.highlighted_clip_slot = slot
                selected["clip"] = clip
                if slot.has_clip and hasattr(view, "detail_clip"):
                    view.detail_clip = slot.clip
            if device is not None:
                view.select_device(self._ctx._device_at(track, device))
                selected["device"] = device
        if not selected:
            raise _invalid_argument(message="Nothing to select", hint="Pass track and/or scene.")
        return {"selected": selected}

    def view_show(self, view_name: str) -> dict[str, Any]:
        if view_name not in _VIEWS:
            raise _invalid_argument(
                message=f"view must be one of {', '.join(_VIEWS)}", hint="Pick a listed view."
            )
        how, live_name = _VIEWS[view_name]
        app_view = self._ctx._application().view
        if how == "focus":
            app_view.focus_view(live_name)
        else:
            app_view.show_view(live_name)
        return {"view": view_name}

    def view_follow_set(self, enabled: bool) -> dict[str, Any]:
        view = self._ctx._song().view
        view.follow_song = bool(enabled)
        return {"follow_song": bool(view.follow_song)}

    # ---- recording (not undo steps) ----

    def record_state_get(self) -> dict[str, Any]:
        song = self._ctx._song()
        state = {flag: bool(getattr(song, flag, False)) for flag in _RECORD_FLAGS}
        state["count_in"] = int(getattr(song, "count_in_duration", 0))
        state["record_mode"] = bool(getattr(song, "record_mode", False))
        state["is_counting_in"] = bool(getattr(song, "is_counting_in", False))
        state["can_capture_midi"] = bool(getattr(song, "can_capture_midi", False))
        return state

    def record_set(self, values: dict[str, Any]) -> dict[str, Any]:
        song = self._ctx._song()
        for flag in _RECORD_FLAGS:
            if flag in values:
                setattr(song, flag, bool(values[flag]))
        if "count_in" in values:
            song.count_in_duration = int(values["count_in"])
        return self.record_state_get()

    def capture_midi(self) -> dict[str, Any]:
        song = self._ctx._song()
        if not getattr(song, "can_capture_midi", False):
            raise _invalid_argument(
                message="Nothing to capture: no recent MIDI input",
                hint="Play something on an armed or monitored MIDI track first.",
            )
        song.capture_midi()
        return {"captured": True}
