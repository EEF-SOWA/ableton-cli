from __future__ import annotations

from collections.abc import Callable
from typing import Any

from .command_backend_contract import CommandBackend, CommandError, RemoteErrorCode
from .command_backend_validators import (
    _as_bool,
    _as_float,
    _device_ref,
    _device_track_ref,
    _non_empty_string,
    _optional_int,
    _parameter_ref,
    _track_index,
)

Handler = Callable[[CommandBackend, dict[str, Any]], dict[str, Any]]

_DEVICE_KINDS = ("chain", "drum_pad", "simpler", "device", "parameter", "envelope")
_TRACK_KINDS = ("track", "return_track", "clip", "clip_slot", "arrangement_clip", "take_lane")
_KINDS = (
    "song",
    "application",
    "master_track",
    "scene",
    "groove",
    "cue_point",
    "tuning_system",
    "browser",
    *_TRACK_KINDS,
    *_DEVICE_KINDS,
)


def _invalid(message: str, hint: str) -> CommandError:
    return CommandError(code=RemoteErrorCode.INVALID_ARGUMENT, message=message, hint=hint)


def _device(backend: CommandBackend, args: dict[str, Any]) -> tuple[Any, Any]:
    track = backend.resolve_device_track_ref(_device_track_ref(args.get("track_ref")))
    device = backend.resolve_device_ref(track, _device_ref(args.get("device_ref")))
    return track, device


def _target(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    kind = args.get("kind")
    if kind not in _KINDS:
        raise _invalid(f"kind must be one of {', '.join(_KINDS)}", "Pass a target kind.")
    target: dict[str, Any] = {"kind": kind}
    if kind in _TRACK_KINDS:
        target["track"] = _track_index("track", args.get("track"))
    if kind in ("clip", "clip_slot", "arrangement_clip"):
        target["clip"] = _track_index("clip", args.get("clip"))
    if kind == "take_lane":
        target["lane"] = _track_index("lane", args.get("lane"))
    if kind == "scene":
        target["scene"] = _track_index("scene", args.get("scene"))
    if kind == "groove":
        target["groove"] = _track_index("groove", args.get("groove"))
    if kind == "cue_point":
        target["cue"] = _track_index("cue", args.get("cue"))
    if kind in _DEVICE_KINDS:
        target["track"], target["device"] = _device(backend, args)
    if kind == "chain":
        target["chain"] = _track_index("chain", args.get("chain"))
    if kind == "drum_pad":
        target["note"] = _track_index("note", args.get("note"))
    if kind in ("parameter", "envelope"):
        target["parameter"] = _track_index("parameter", args.get("parameter"))
    if kind == "envelope":
        target["clip"] = _track_index("clip", args.get("clip"))
    return target


def _handle_lom_get(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.lom_get(_target(backend, args))


def _handle_lom_set(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    if "value" not in args:
        raise _invalid("value is required", "Pass the new value.")
    prop = _non_empty_string("prop", args.get("prop"))
    return backend.lom_set(_target(backend, args), prop, args["value"])


def _method_call(args: dict[str, Any]) -> tuple[str, list[Any]]:
    method = _non_empty_string("method", args.get("method"))
    call_args = args.get("args") or []
    if not isinstance(call_args, list):
        raise _invalid("args must be a list", "Pass the method arguments as a JSON list.")
    return method, call_args


def _handle_lom_call(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.lom_call(_target(backend, args), *_method_call(args))


def _handle_lom_query(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.lom_query(_target(backend, args), *_method_call(args))


def _handle_lom_describe(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.lom_describe(_target(backend, args))


def _handle_tracks_duplicate(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.tracks_duplicate(_track_index("track", args.get("track")))


def _handle_scenes_duplicate(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.scenes_duplicate(_track_index("scene", args.get("scene")))


def _handle_track_stop_clips(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.track_stop_clips(_track_index("track", args.get("track")))


def _track_clip(args: dict[str, Any]) -> tuple[int, int]:
    return _track_index("track", args.get("track")), _track_index("clip", args.get("clip"))


def _handle_track_clip_to_arrangement(
    backend: CommandBackend, args: dict[str, Any]
) -> dict[str, Any]:
    track, clip = _track_clip(args)
    time = _as_float("time", args.get("time"))
    if time < 0:
        raise _invalid("time must be >= 0", "Pass a beat position.")
    return backend.track_clip_to_arrangement(track, clip, time)


def _handle_clip_duplicate_loop(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.clip_duplicate_loop(*_track_clip(args))


def _handle_clip_crop(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.clip_crop(*_track_clip(args))


def _handle_cue_jump(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.cue_jump(_non_empty_string("direction", args.get("direction")))


def _handle_song_jump_by(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.song_jump_by(_as_float("beats", args.get("beats")))


def _handle_song_reenable_automation(
    backend: CommandBackend, _args: dict[str, Any]
) -> dict[str, Any]:
    return backend.song_reenable_automation()


def _handle_chain_insert(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    track, device = _device(backend, args)
    return backend.chain_insert(track, device, _optional_int("index", args.get("index")))


def _handle_rack_variation(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    track, device = _device(backend, args)
    action = _non_empty_string("action", args.get("action"))
    return backend.rack_variation(track, device, action, _optional_int("index", args.get("index")))


def _handle_rack_macros_randomize(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.rack_macros_randomize(*_device(backend, args))


def _handle_device_parameter_reset(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    track, device = _device(backend, args)
    parameter = backend.resolve_parameter_ref(
        track, device, _parameter_ref(args.get("parameter_ref"))
    )
    return backend.device_parameter_reset(track, device, parameter)


def _handle_view_select(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    track = device = None
    if args.get("track_ref") is not None:
        track = backend.resolve_device_track_ref(_device_track_ref(args.get("track_ref")))
        if args.get("device_ref") is not None:
            device = backend.resolve_device_ref(track, _device_ref(args.get("device_ref")))
    elif args.get("device_ref") is not None or args.get("clip") is not None:
        raise _invalid("clip and device_ref need track_ref", "Pass the track too.")
    return backend.view_select(
        track,
        _optional_int("scene", args.get("scene")),
        _optional_int("clip", args.get("clip")),
        device,
    )


def _handle_view_show(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.view_show(_non_empty_string("view", args.get("view")))


def _handle_view_follow_set(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    return backend.view_follow_set(_as_bool("enabled", args.get("enabled")))


def _handle_record_state_get(backend: CommandBackend, _args: dict[str, Any]) -> dict[str, Any]:
    return backend.record_state_get()


def _handle_record_set(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
    values: dict[str, Any] = {}
    for flag in ("session_record", "arrangement_overdub", "punch_in", "punch_out"):
        if args.get(flag) is not None:
            values[flag] = _as_bool(flag, args.get(flag))
    if args.get("count_in") is not None:
        count_in = _optional_int("count_in", args.get("count_in"))
        if count_in not in (0, 1, 2, 3):
            raise _invalid("count_in must be 0..3 (none, 1, 2 or 4 bars)", "Pass 0..3.")
        values["count_in"] = count_in
    if not values:
        raise _invalid("Nothing to set", "Pass at least one recording flag.")
    return backend.record_set(values)


def _handle_capture_midi(backend: CommandBackend, _args: dict[str, Any]) -> dict[str, Any]:
    return backend.capture_midi()


EXTENDED_HANDLERS: dict[str, Handler] = {
    "capture_midi": _handle_capture_midi,
    "chain_insert": _handle_chain_insert,
    "clip_crop": _handle_clip_crop,
    "clip_duplicate_loop": _handle_clip_duplicate_loop,
    "cue_jump": _handle_cue_jump,
    "device_parameter_reset": _handle_device_parameter_reset,
    "lom_get": _handle_lom_get,
    "lom_set": _handle_lom_set,
    "lom_call": _handle_lom_call,
    "lom_describe": _handle_lom_describe,
    "lom_query": _handle_lom_query,
    "rack_macros_randomize": _handle_rack_macros_randomize,
    "rack_variation": _handle_rack_variation,
    "record_set": _handle_record_set,
    "record_state_get": _handle_record_state_get,
    "scenes_duplicate": _handle_scenes_duplicate,
    "song_jump_by": _handle_song_jump_by,
    "song_reenable_automation": _handle_song_reenable_automation,
    "track_clip_to_arrangement": _handle_track_clip_to_arrangement,
    "track_stop_clips": _handle_track_stop_clips,
    "tracks_duplicate": _handle_tracks_duplicate,
    "view_follow_set": _handle_view_follow_set,
    "view_select": _handle_view_select,
    "view_show": _handle_view_show,
}
