from __future__ import annotations

import json
from collections.abc import Callable
from typing import Annotated, Any

import typer

from ..refs import RefPayload
from ..runtime import execute_command, get_client

lom_app = typer.Typer(help="Live Object Model property commands", no_args_is_help=True)
arrange_app = typer.Typer(help="Arrangement and song navigation commands", no_args_is_help=True)
clip_edit_app = typer.Typer(help="Clip loop edit commands", no_args_is_help=True)
rack_app = typer.Typer(help="Rack chain, variation and macro commands", no_args_is_help=True)
view_app = typer.Typer(help="Live view and selection commands", no_args_is_help=True)
record_app = typer.Typer(help="Record flags and MIDI capture", no_args_is_help=True)

_LOM_KIND = (
    "Target kind: song, application, track, return_track, master_track, scene, clip, clip_slot, "
    "arrangement_clip, take_lane, groove, cue_point, tuning_system, browser, device, parameter, "
    "envelope, chain, drum_pad or simpler"
)

TrackArg = Annotated[int, typer.Argument(help="Track index (0-based)")]
SceneArg = Annotated[int, typer.Argument(help="Scene index (0-based)")]
ClipArg = Annotated[int, typer.Argument(help="Clip index (0-based)")]
DeviceArg = Annotated[int, typer.Argument(help="Device index on the track (0-based)")]
TrackOpt = Annotated[int | None, typer.Option("--track", help="Track index (0-based)")]
SceneOpt = Annotated[int | None, typer.Option("--scene", help="Scene index (0-based)")]
ClipOpt = Annotated[int | None, typer.Option("--clip", help="Clip index (0-based)")]
DeviceTrackOpt = Annotated[
    int | None, typer.Option("--device-track", help="Track index of the device (0-based)")
]
DeviceOpt = Annotated[int | None, typer.Option("--device", help="Device index (0-based)")]
ChainOpt = Annotated[int | None, typer.Option("--chain", help="Chain index (0-based)")]
NoteOpt = Annotated[int | None, typer.Option("--note", help="Drum pad MIDI note (0-127)")]
ParameterOpt = Annotated[
    int | None, typer.Option("--parameter", help="Device parameter index (0-based)")
]
LaneOpt = Annotated[int | None, typer.Option("--lane", help="Take lane index (0-based)")]
GrooveOpt = Annotated[int | None, typer.Option("--groove", help="Groove pool index (0-based)")]
CueOpt = Annotated[int | None, typer.Option("--cue", help="Cue point index (0-based)")]


def _run(
    ctx: typer.Context,
    command: str,
    args: dict[str, Any],
    call: Callable[[Any], dict[str, Any]],
) -> None:
    execute_command(ctx, command=command, args=args, action=lambda: call(get_client(ctx)))


def _index_ref(index: int) -> RefPayload:
    return {"mode": "index", "index": index}


def _optional_index_ref(index: int | None) -> RefPayload | None:
    return None if index is None else _index_ref(index)


def _parse_value(raw: str) -> Any:
    # JSON keeps true, 120.5 and "trigger" typed; anything that is not JSON goes as text.
    try:
        return json.loads(raw)
    except json.JSONDecodeError:
        return raw


def _lom_kwargs(params: dict[str, Any]) -> dict[str, Any]:
    """Target payload from the shared lom options in click's ctx.params."""
    return {
        "kind": params["kind"],
        "track": params["track"],
        "clip": params["clip"],
        "scene": params["scene"],
        "track_ref": _optional_index_ref(params["device_track"]),
        "device_ref": _optional_index_ref(params["device"]),
        "chain": params["chain"],
        "note": params["note"],
        "parameter": params["parameter"],
        "lane": params["lane"],
        "groove": params["groove"],
        "cue": params["cue"],
    }


@lom_app.command("get")
def lom_get(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help=_LOM_KIND)],
    track: TrackOpt = None,
    clip: ClipOpt = None,
    scene: SceneOpt = None,
    device_track: DeviceTrackOpt = None,
    device: DeviceOpt = None,
    chain: ChainOpt = None,
    note: NoteOpt = None,
    parameter: ParameterOpt = None,
    lane: LaneOpt = None,
    groove: GrooveOpt = None,
    cue: CueOpt = None,
) -> None:
    """Read the whitelisted properties of one Live object."""
    kwargs = _lom_kwargs(ctx.params)
    _run(ctx, "lom get", kwargs, lambda c: c.lom_get(**kwargs))


# Negative values such as -10 would otherwise be parsed as unknown options.
@lom_app.command("set", context_settings={"ignore_unknown_options": True})
def lom_set(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help=_LOM_KIND)],
    prop: Annotated[str, typer.Argument(help="Property name, e.g. launch_mode")],
    value: Annotated[str, typer.Argument(help='JSON or text, e.g. 120.5, true or "trigger"')],
    track: TrackOpt = None,
    clip: ClipOpt = None,
    scene: SceneOpt = None,
    device_track: DeviceTrackOpt = None,
    device: DeviceOpt = None,
    chain: ChainOpt = None,
    note: NoteOpt = None,
    parameter: ParameterOpt = None,
    lane: LaneOpt = None,
    groove: GrooveOpt = None,
    cue: CueOpt = None,
) -> None:
    """Set one whitelisted property of a Live object."""
    kwargs = {
        **_lom_kwargs(ctx.params),
        "prop": prop,
        "value": _parse_value(value),
    }
    _run(ctx, "lom set", kwargs, lambda c: c.lom_set(**kwargs))


# Negative arguments such as -2 would otherwise be parsed as unknown options.
@lom_app.command("call", context_settings={"ignore_unknown_options": True})
def lom_call(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help=_LOM_KIND)],
    method: Annotated[str, typer.Argument(help="Method name, e.g. jump_to_next_cue")],
    args: Annotated[
        list[str] | None, typer.Argument(help="Method arguments in order, as JSON or text")
    ] = None,
    track: TrackOpt = None,
    clip: ClipOpt = None,
    scene: SceneOpt = None,
    device_track: DeviceTrackOpt = None,
    device: DeviceOpt = None,
    chain: ChainOpt = None,
    note: NoteOpt = None,
    parameter: ParameterOpt = None,
    lane: LaneOpt = None,
    groove: GrooveOpt = None,
    cue: CueOpt = None,
) -> None:
    """Call one whitelisted method of a Live object."""
    kwargs = {
        **_lom_kwargs(ctx.params),
        "method": method,
        "args": [_parse_value(arg) for arg in args or []],
    }
    _run(ctx, "lom call", kwargs, lambda c: c.lom_call(**kwargs))


# Negative arguments such as -2 would otherwise be parsed as unknown options.
@lom_app.command("query", context_settings={"ignore_unknown_options": True})
def lom_query(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help=_LOM_KIND)],
    method: Annotated[str, typer.Argument(help="Method name, e.g. get_version_string")],
    args: Annotated[
        list[str] | None, typer.Argument(help="Method arguments in order, as JSON or text")
    ] = None,
    track: TrackOpt = None,
    clip: ClipOpt = None,
    scene: SceneOpt = None,
    device_track: DeviceTrackOpt = None,
    device: DeviceOpt = None,
    chain: ChainOpt = None,
    note: NoteOpt = None,
    parameter: ParameterOpt = None,
    lane: LaneOpt = None,
    groove: GrooveOpt = None,
    cue: CueOpt = None,
) -> None:
    """Call one whitelisted read-only method of a Live object."""
    kwargs = {
        **_lom_kwargs(ctx.params),
        "method": method,
        "args": [_parse_value(arg) for arg in args or []],
    }
    _run(ctx, "lom query", kwargs, lambda c: c.lom_query(**kwargs))


@lom_app.command("describe")
def lom_describe(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help=_LOM_KIND)],
    track: TrackOpt = None,
    clip: ClipOpt = None,
    scene: SceneOpt = None,
    device_track: DeviceTrackOpt = None,
    device: DeviceOpt = None,
    chain: ChainOpt = None,
    note: NoteOpt = None,
    parameter: ParameterOpt = None,
    lane: LaneOpt = None,
    groove: GrooveOpt = None,
    cue: CueOpt = None,
) -> None:
    """List the whitelisted properties and methods of a Live object and its unlisted names."""
    kwargs = _lom_kwargs(ctx.params)
    _run(ctx, "lom describe", kwargs, lambda c: c.lom_describe(**kwargs))


@arrange_app.command("duplicate-track")
def arrange_duplicate_track(ctx: typer.Context, track: TrackArg) -> None:
    """Duplicate a track, inserting the copy after it."""
    _run(ctx, "arrange duplicate-track", {"track": track}, lambda c: c.tracks_duplicate(track))


@arrange_app.command("duplicate-scene")
def arrange_duplicate_scene(ctx: typer.Context, scene: SceneArg) -> None:
    """Duplicate a scene, inserting the copy after it."""
    _run(ctx, "arrange duplicate-scene", {"scene": scene}, lambda c: c.scenes_duplicate(scene))


@arrange_app.command("stop-track")
def arrange_stop_track(ctx: typer.Context, track: TrackArg) -> None:
    """Stop every clip on a track."""
    _run(ctx, "arrange stop-track", {"track": track}, lambda c: c.track_stop_clips(track))


@arrange_app.command("clip-to-arrangement")
def arrange_clip_to_arrangement(
    ctx: typer.Context,
    track: TrackArg,
    clip: ClipArg,
    time: Annotated[float, typer.Argument(help="Arrangement start in beats (>= 0)")],
) -> None:
    """Copy a session clip to the arrangement at a beat position."""
    args = {"track": track, "clip": clip, "time": time}
    _run(
        ctx,
        "arrange clip-to-arrangement",
        args,
        lambda c: c.track_clip_to_arrangement(track, clip, time),
    )


@arrange_app.command("cue-jump")
def arrange_cue_jump(
    ctx: typer.Context,
    direction: Annotated[str, typer.Argument(help="next or prev")],
) -> None:
    """Jump the playhead to the next or previous locator."""
    _run(ctx, "arrange cue-jump", {"direction": direction}, lambda c: c.cue_jump(direction))


@arrange_app.command("jump-by", context_settings={"ignore_unknown_options": True})
def arrange_jump_by(
    ctx: typer.Context,
    beats: Annotated[float, typer.Argument(help="Beats to move; negative jumps backward")],
) -> None:
    """Move the playhead by a number of beats."""
    _run(ctx, "arrange jump-by", {"beats": beats}, lambda c: c.song_jump_by(beats))


@arrange_app.command("reenable-automation")
def arrange_reenable_automation(ctx: typer.Context) -> None:
    """Re-enable all automation, discarding manual overrides."""
    _run(ctx, "arrange reenable-automation", {}, lambda c: c.song_reenable_automation())


@clip_edit_app.command("duplicate-loop")
def clip_edit_duplicate_loop(ctx: typer.Context, track: TrackArg, clip: ClipArg) -> None:
    """Repeat the loop content once more and double the loop length."""
    _run(
        ctx,
        "clip-edit duplicate-loop",
        {"track": track, "clip": clip},
        lambda c: c.clip_duplicate_loop(track, clip),
    )


@clip_edit_app.command("crop")
def clip_edit_crop(ctx: typer.Context, track: TrackArg, clip: ClipArg) -> None:
    """Crop a clip to its loop; content outside the loop is removed."""
    _run(ctx, "clip-edit crop", {"track": track, "clip": clip}, lambda c: c.clip_crop(track, clip))


@rack_app.command("chain-insert")
def rack_chain_insert(
    ctx: typer.Context,
    track: TrackArg,
    device: DeviceArg,
    index: Annotated[
        int | None,
        typer.Option("--index", help="Insert position (0-based); omit to append"),
    ] = None,
) -> None:
    """Insert an empty chain into a rack device."""
    args = {"track": track, "device": device, "index": index}
    _run(
        ctx,
        "rack chain-insert",
        args,
        lambda c: c.chain_insert(_index_ref(track), _index_ref(device), index),
    )


@rack_app.command("variation")
def rack_variation(
    ctx: typer.Context,
    track: TrackArg,
    device: DeviceArg,
    action: Annotated[str, typer.Argument(help="store, recall or delete")],
    index: Annotated[
        int | None,
        typer.Option("--index", help="Variation index (0-based); needed for recall and delete"),
    ] = None,
) -> None:
    """Store, recall or delete a rack macro variation."""
    args = {"track": track, "device": device, "action": action, "index": index}
    _run(
        ctx,
        "rack variation",
        args,
        lambda c: c.rack_variation(_index_ref(track), _index_ref(device), action, index),
    )


@rack_app.command("randomize")
def rack_randomize(ctx: typer.Context, track: TrackArg, device: DeviceArg) -> None:
    """Randomize the macro controls of a rack device."""
    _run(
        ctx,
        "rack randomize",
        {"track": track, "device": device},
        lambda c: c.rack_macros_randomize(_index_ref(track), _index_ref(device)),
    )


@rack_app.command("param-reset")
def rack_param_reset(
    ctx: typer.Context,
    track: TrackArg,
    device: DeviceArg,
    parameter: Annotated[int, typer.Argument(help="Parameter index (0-based)")],
) -> None:
    """Reset one device parameter to its default value."""
    args = {"track": track, "device": device, "parameter": parameter}
    _run(
        ctx,
        "rack param-reset",
        args,
        lambda c: c.device_parameter_reset(
            _index_ref(track), _index_ref(device), _index_ref(parameter)
        ),
    )


@view_app.command("select")
def view_select(
    ctx: typer.Context,
    track: TrackOpt = None,
    scene: SceneOpt = None,
    clip: ClipOpt = None,
    device: DeviceOpt = None,
) -> None:
    """Select a track, scene, clip or device in Live's UI."""
    kwargs = {
        "track_ref": _optional_index_ref(track),
        "scene": scene,
        "clip": clip,
        "device_ref": _optional_index_ref(device),
    }
    _run(ctx, "view select", kwargs, lambda c: c.view_select(**kwargs))


@view_app.command("show")
def view_show(
    ctx: typer.Context,
    view: Annotated[
        str,
        typer.Argument(help="session, arranger, browser, detail, detail_clip or detail_device"),
    ],
) -> None:
    """Show or focus one of Live's views."""
    _run(ctx, "view show", {"view": view}, lambda c: c.view_show(view))


@view_app.command("follow")
def view_follow(
    ctx: typer.Context,
    enabled: Annotated[bool, typer.Argument(help="true or false")],
) -> None:
    """Turn Follow (arrangement auto-scroll) on or off."""
    _run(ctx, "view follow", {"enabled": enabled}, lambda c: c.view_follow_set(enabled))


@record_app.command("status")
def record_status(ctx: typer.Context) -> None:
    """Read the record flags, count-in and MIDI capture state."""
    _run(ctx, "record status", {}, lambda c: c.record_state_get())


@record_app.command("set")
def record_set(
    ctx: typer.Context,
    session_record: Annotated[
        bool | None,
        typer.Option("--session-record/--no-session-record", help="Session record"),
    ] = None,
    arrangement_overdub: Annotated[
        bool | None,
        typer.Option("--overdub/--no-overdub", help="Arrangement overdub"),
    ] = None,
    punch_in: Annotated[
        bool | None,
        typer.Option("--punch-in/--no-punch-in", help="Punch in"),
    ] = None,
    punch_out: Annotated[
        bool | None,
        typer.Option("--punch-out/--no-punch-out", help="Punch out"),
    ] = None,
    count_in: Annotated[
        int | None,
        typer.Option("--count-in", help="0 none, 1 = 1 bar, 2 = 2 bars, 3 = 4 bars"),
    ] = None,
) -> None:
    """Set record flags; flags you do not pass are left as they are."""
    flags = {
        "session_record": session_record,
        "arrangement_overdub": arrangement_overdub,
        "punch_in": punch_in,
        "punch_out": punch_out,
        "count_in": count_in,
    }
    given = {key: value for key, value in flags.items() if value is not None}
    _run(ctx, "record set", given, lambda c: c.record_set(**given))


@record_app.command("capture-midi")
def record_capture_midi(ctx: typer.Context) -> None:
    """Capture recently played MIDI into a new clip."""
    _run(ctx, "record capture-midi", {}, lambda c: c.capture_midi())


def register(app: typer.Typer) -> None:
    app.add_typer(lom_app, name="lom")
    app.add_typer(arrange_app, name="arrange")
    app.add_typer(clip_edit_app, name="clip-edit")
    app.add_typer(rack_app, name="rack")
    app.add_typer(view_app, name="view")
    app.add_typer(record_app, name="record")
