"""Offline Live Set (``.als``) commands.

These read set files directly and never contact Live or the Remote Script.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Annotated, Any

import typer

from ..envelope_shapes import generate_curved_shape_points, generate_shape_points
from ..errors import read_only_violation
from ..liveset.diff import diff_live_sets
from ..liveset.document import load_live_set
from ..liveset.inspect import inspect_live_set
from ..liveset.lint import lint_live_set, require_no_errors
from ..liveset.ops.automation import AutomationScope, write_automation
from ..liveset.ops.clip_audio import replace_clip_audio
from ..liveset.ops.follow_actions import write_follow_action
from ..liveset.ops.groups import create_group
from ..liveset.ops.locators import replace_locators
from ..liveset.ops.modulators import map_lfo
from ..liveset.ops.plugin_params import (
    configure_plugin_parameters,
    list_plugin_parameters,
    load_plugin_preset,
)
from ..liveset.ops.tempo import write_tempo
from ..liveset.plugins_db import list_scanned_plugins
from ..liveset.save import require_new_output, save_live_set
from ..runtime import execute_command, get_runtime
from ._validation import invalid_argument, parse_envelope_points_json

set_app = typer.Typer(help="Offline Live Set (.als) file commands", no_args_is_help=True)
automation_app = typer.Typer(help="Arrangement automation lanes", no_args_is_help=True)
clip_app = typer.Typer(help="Offline clip commands", no_args_is_help=True)
locators_app = typer.Typer(help="Arrangement locators", no_args_is_help=True)
group_app = typer.Typer(help="Track group commands", no_args_is_help=True)
tempo_app = typer.Typer(help="Tempo commands", no_args_is_help=True)
plugins_app = typer.Typer(
    help="Offline Live plug-in database and plug-in parameters", no_args_is_help=True
)
modulator_app = typer.Typer(help="Max for Live modulator mappings", no_args_is_help=True)
set_app.add_typer(automation_app, name="automation")
set_app.add_typer(clip_app, name="clip")
set_app.add_typer(locators_app, name="locators")
set_app.add_typer(group_app, name="group")
set_app.add_typer(tempo_app, name="tempo")
set_app.add_typer(plugins_app, name="plugins")
set_app.add_typer(modulator_app, name="modulator")

SetPathOption = Annotated[Path, typer.Option("--path", help="Live Set (.als) path")]
DbOption = Annotated[Path | None, typer.Option("--db", help="Explicit Live-plugins-*.db path")]
TrackIndexOption = Annotated[
    int | None, typer.Option("--track-index", min=0, help="Regular track index")
]
TrackNameOption = Annotated[str | None, typer.Option("--track-name", help="Track name")]
ReturnTrackIndexOption = Annotated[
    int | None, typer.Option("--return-track-index", min=0, help="Return track index")
]
MainOption = Annotated[bool, typer.Option("--main", help="Target the main track")]
DeviceIndexOption = Annotated[
    int, typer.Option("--device-index", min=0, help="Top-level plug-in device index")
]
FOLLOW_ACTION_HELP = "play-again | stop | previous | next | first | last | any | other | none"


@set_app.command("inspect")
def set_inspect(ctx: typer.Context, path: SetPathOption) -> None:
    execute_command(
        ctx,
        command="set inspect",
        args={"path": str(path)},
        action=lambda: inspect_live_set(load_live_set(path)),
    )


@set_app.command("lint")
def set_lint(ctx: typer.Context, path: SetPathOption) -> None:
    execute_command(
        ctx,
        command="set lint",
        args={"path": str(path)},
        action=lambda: require_no_errors(lint_live_set(load_live_set(path))),
    )


@set_app.command("diff")
def set_diff(
    ctx: typer.Context,
    from_path: Annotated[Path, typer.Option("--from", help="Earlier Live Set (.als) path")],
    to_path: Annotated[Path, typer.Option("--to", help="Later Live Set (.als) path")],
) -> None:
    execute_command(
        ctx,
        command="set diff",
        args={"from": str(from_path), "to": str(to_path)},
        action=lambda: diff_live_sets(load_live_set(from_path), load_live_set(to_path)),
    )


def _automation_scope(
    track_index: int | None, track_name: str | None, return_track_index: int | None, main: bool
) -> AutomationScope:
    chosen = [
        option
        for option, given in (
            ("--track-index", track_index is not None),
            ("--track-name", track_name is not None),
            ("--return-track-index", return_track_index is not None),
            ("--main", main),
        )
        if given
    ]
    if len(chosen) != 1:
        raise invalid_argument(
            message=f"Pass exactly one track selector, got {chosen or 'none'}",
            hint="Use one of --track-index, --track-name, --return-track-index or --main.",
        )
    if main:
        return AutomationScope("main")
    if return_track_index is not None:
        return AutomationScope("return", index=return_track_index)
    return AutomationScope("track", index=track_index, name=track_name)


@automation_app.command("write")
def set_automation_write(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    target: Annotated[
        str,
        typer.Option(
            "--target",
            help="mixer.volume | mixer.pan | mixer.tempo | send.<index> | device.<index>.<Tag> "
            "| device.<index>.param.<PluginParameterId>",
        ),
    ],
    points_json: Annotated[
        str,
        typer.Option(
            "--points-json",
            help='JSON array of {"time","value"} breakpoints (optional curve_control_1_x/y, 2_x/y)',
        ),
    ],
    track_index: Annotated[
        int | None, typer.Option("--track-index", min=0, help="Regular track index")
    ] = None,
    track_name: Annotated[str | None, typer.Option("--track-name", help="Track name")] = None,
    return_track_index: Annotated[
        int | None, typer.Option("--return-track-index", min=0, help="Return track index")
    ] = None,
    main: Annotated[bool, typer.Option("--main", help="Target the main track")] = False,
) -> None:
    command = "set automation write"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        scope = _automation_scope(track_index, track_name, return_track_index, main)
        points = parse_envelope_points_json(points_json, allow_curve=True)
        require_new_output(path, out)
        document = load_live_set(path)
        summary = write_automation(document, scope, target, points)
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "target": target,
            "track_index": track_index,
            "track_name": track_name,
            "return_track_index": return_track_index,
            "main": main,
        },
        action=_run,
    )


def _run_automation_shape(
    ctx: typer.Context,
    path: Path,
    out: Path,
    target: str,
    scope: AutomationScope,
    shape_spec: dict[str, Any],
) -> dict[str, Any]:
    if get_runtime(ctx).read_only:
        raise read_only_violation("set automation shape")
    shape = str(shape_spec["shape"])
    try:
        if shape_spec.get("curved"):
            points = generate_curved_shape_points(
                shape,
                from_value=float(shape_spec["from_value"]),
                to_value=float(shape_spec["to_value"]),
                start=float(shape_spec["start"]),
                length=float(shape_spec["length"]),
            )
        else:
            points = generate_shape_points(
                shape,
                from_value=float(shape_spec["from_value"]),
                to_value=float(shape_spec["to_value"]),
                start=float(shape_spec["start"]),
                length=float(shape_spec["length"]),
                resolution=int(shape_spec["resolution"]),
                rate=float(shape_spec["rate"]),
            )
    except ValueError as exc:
        raise invalid_argument(
            message=str(exc),
            hint="Check --shape, --length, and --resolution.",
        ) from exc
    require_new_output(path, out)
    document = load_live_set(path)
    summary = write_automation(document, scope, target, points)
    save_live_set(document, out)
    return {"path": str(path), "out": str(out), "shape": shape, **summary}


@automation_app.command("shape")
def set_automation_shape(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    target: Annotated[str, typer.Option("--target", help="Automation target")],
    shape: Annotated[str, typer.Option("--shape", help="ramp|exp|scurve|lfo-sine|lfo-square")],
    from_value: Annotated[float, typer.Option("--from", help="Starting value")],
    to_value: Annotated[float, typer.Option("--to", help="Ending value")],
    start: Annotated[float, typer.Option("--start", help="Start beat")] = 0.0,
    length: Annotated[float, typer.Option("--length", help="Duration in beats")] = 4.0,
    resolution: Annotated[int, typer.Option("--resolution", help="Breakpoint count")] = 16,
    rate: Annotated[float, typer.Option("--rate", help="Cycles over length for LFO shapes")] = 1.0,
    curved: Annotated[
        bool,
        typer.Option("--curved", help="Emit native Live 12 Bezier curve handles (2 breakpoints)"),
    ] = False,
    track_index: Annotated[int | None, typer.Option("--track-index", min=0)] = None,
    track_name: Annotated[str | None, typer.Option("--track-name")] = None,
    return_track_index: Annotated[int | None, typer.Option("--return-track-index", min=0)] = None,
    main: Annotated[bool, typer.Option("--main")] = False,
) -> None:
    execute_command(
        ctx,
        command="set automation shape",
        args={"path": str(path), "out": str(out), "target": target, "shape": shape},
        action=lambda: _run_automation_shape(
            ctx,
            path,
            out,
            target,
            _automation_scope(track_index, track_name, return_track_index, main),
            {
                "shape": shape,
                "from_value": from_value,
                "to_value": to_value,
                "start": start,
                "length": length,
                "resolution": resolution,
                "rate": rate,
                "curved": curved,
            },
        ),
    )


@locators_app.command("replace")
def set_locators_replace(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    locators_json: Annotated[
        str, typer.Option("--locators-json", help="JSON array of {time,name}")
    ],
) -> None:
    command = "set locators replace"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        try:
            locators = json.loads(locators_json)
        except json.JSONDecodeError as exc:
            raise invalid_argument(
                message=f"locators_json must be valid JSON: {exc.msg}",
                hint="Pass a JSON array.",
            ) from exc
        if not isinstance(locators, list):
            raise invalid_argument(
                message="locators_json must decode to an array",
                hint="Pass a JSON array.",
            )
        require_new_output(path, out)
        document = load_live_set(path)
        summary = replace_locators(document, locators)
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={"path": str(path), "out": str(out)},
        action=_run,
    )


@clip_app.command("replace-audio")
def set_clip_replace_audio(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    audio_path: Annotated[Path, typer.Option("--audio-path", help="Replacement audio file path")],
    track_index: Annotated[
        int | None, typer.Option("--track-index", min=0, help="Regular audio track index")
    ] = None,
    track_name: Annotated[str | None, typer.Option("--track-name", help="Track name")] = None,
    scene: Annotated[
        int | None, typer.Option("--scene", min=0, help="Session clip scene index")
    ] = None,
    start: Annotated[
        float | None, typer.Option("--start", min=0, help="Arrangement clip start in beats")
    ] = None,
    clamp_markers: Annotated[
        bool,
        typer.Option(
            "--clamp-markers", help="Cap clip end and loop end markers at the new WAV length"
        ),
    ] = False,
) -> None:
    """Replace an audio clip's source file offline, preserving warp markers, gain, and envelopes."""
    command = "set clip replace-audio"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        if (track_index is None) == (track_name is None):
            raise invalid_argument(
                message="Pass exactly one of --track-index or --track-name",
                hint="Use the track index or name from 'set inspect'.",
            )
        if (scene is None) == (start is None):
            raise invalid_argument(
                message="Pass exactly one of --scene or --start",
                hint="Use --scene for a session clip or --start (beats) for an arrangement clip.",
            )
        require_new_output(path, out)
        document = load_live_set(path)
        summary = replace_clip_audio(
            document,
            AutomationScope("track", index=track_index, name=track_name),
            scene=scene,
            start=start,
            audio_path=audio_path,
            output_path=out,
            clamp_markers=clamp_markers,
        )
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "audio_path": str(audio_path),
            "track_index": track_index,
            "track_name": track_name,
            "scene": scene,
            "start": start,
            "clamp_markers": clamp_markers,
        },
        action=_run,
    )


@set_app.command("follow-action")
def set_follow_action(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    track_index: Annotated[
        int | None, typer.Option("--track-index", min=0, help="Regular track index")
    ] = None,
    track_name: Annotated[str | None, typer.Option("--track-name", help="Track name")] = None,
    scene: Annotated[
        int | None, typer.Option("--scene", min=0, help="Session clip scene index")
    ] = None,
    start: Annotated[
        float | None, typer.Option("--start", min=0, help="Arrangement clip start in beats")
    ] = None,
    action_a: Annotated[str | None, typer.Option("--action-a", help=FOLLOW_ACTION_HELP)] = None,
    action_b: Annotated[str | None, typer.Option("--action-b", help=FOLLOW_ACTION_HELP)] = None,
    chance_a: Annotated[
        float | None, typer.Option("--chance-a", min=0, max=100, help="Chance A in percent")
    ] = None,
    chance_b: Annotated[
        float | None, typer.Option("--chance-b", min=0, max=100, help="Chance B in percent")
    ] = None,
    time: Annotated[
        float | None, typer.Option("--time", min=0, help="Follow time in beats")
    ] = None,
    linked: Annotated[
        bool | None, typer.Option("--linked/--unlinked", help="Link the follow time to the clip")
    ] = None,
    enabled: Annotated[
        bool | None, typer.Option("--enabled/--disabled", help="Turn the follow action on or off")
    ] = None,
) -> None:
    command = "set follow-action"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        if (track_index is None) == (track_name is None):
            raise invalid_argument(
                message="Pass exactly one of --track-index or --track-name",
                hint="Use the track index or name from 'set inspect'.",
            )
        if (scene is None) == (start is None):
            raise invalid_argument(
                message="Pass exactly one of --scene or --start",
                hint="Use --scene for a session clip or --start (beats) for an arrangement clip.",
            )
        require_new_output(path, out)
        document = load_live_set(path)
        summary = write_follow_action(
            document,
            AutomationScope("track", index=track_index, name=track_name),
            scene=scene,
            start=start,
            action_a=action_a,
            action_b=action_b,
            chance_a=chance_a,
            chance_b=chance_b,
            time=time,
            linked=linked,
            enabled=enabled,
        )
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "track_index": track_index,
            "track_name": track_name,
            "scene": scene,
            "start": start,
            "action_a": action_a,
            "action_b": action_b,
            "chance_a": chance_a,
            "chance_b": chance_b,
            "time": time,
            "linked": linked,
            "enabled": enabled,
        },
        action=_run,
    )


@group_app.command("create")
def set_group_create(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    name: Annotated[str, typer.Option("--name", help="Group track name")],
    track_index: Annotated[
        list[int], typer.Option("--track-index", min=0, help="Track indices to group")
    ],
    color: Annotated[int, typer.Option("--color", help="Group track color index")] = 0,
) -> None:
    command = "set group create"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        require_new_output(path, out)
        document = load_live_set(path)
        summary = create_group(document, track_indices=track_index, name=name, color=color)
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={"path": str(path), "out": str(out), "name": name, "track_index": track_index},
        action=_run,
    )


@tempo_app.command("set")
def set_tempo_set(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    bpm: Annotated[float, typer.Option("--bpm", help="Manual tempo in BPM (20-999)")],
    keep_seconds: Annotated[
        bool,
        typer.Option(
            "--keep-seconds",
            help="Move arrangement clips, locators and automation to keep their time in seconds",
        ),
    ] = False,
    anchor_beat: Annotated[
        float | None,
        typer.Option("--anchor-beat", help="Old beat that stays the reference (default 0)"),
    ] = None,
    anchor_to: Annotated[
        float | None,
        typer.Option("--anchor-to", help="Beat the anchor moves to (default: --anchor-beat)"),
    ] = None,
) -> None:
    command = "set tempo set"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        if not keep_seconds and (anchor_beat is not None or anchor_to is not None):
            raise invalid_argument(
                message="--anchor-beat and --anchor-to need --keep-seconds",
                hint="Add --keep-seconds, or drop the anchor options.",
            )
        require_new_output(path, out)
        document = load_live_set(path)
        summary = write_tempo(
            document,
            bpm,
            keep_seconds=keep_seconds,
            anchor_beat=anchor_beat or 0.0,
            anchor_to=anchor_to,
        )
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "bpm": bpm,
            "keep_seconds": keep_seconds,
            "anchor_beat": anchor_beat,
            "anchor_to": anchor_to,
        },
        action=_run,
    )


@plugins_app.command("list")
def set_plugins_list(
    ctx: typer.Context,
    db: Annotated[Path | None, typer.Option("--db", help="Explicit Live-plugins-*.db path")] = None,
    fmt: Annotated[
        str, typer.Option("--format", help="Filter format: all | vst2 | vst3 | au")
    ] = "all",
    query: Annotated[
        str | None, typer.Option("--query", help="Case-insensitive substring filter")
    ] = None,
    include_disabled: Annotated[
        bool, typer.Option("--include-disabled", help="Include disabled plug-ins")
    ] = False,
) -> None:
    execute_command(
        ctx,
        command="set plugins list",
        args={
            "db": str(db) if db is not None else None,
            "format": fmt,
            "query": query,
            "include_disabled": include_disabled,
        },
        action=lambda: list_scanned_plugins(
            db, fmt=fmt, query=query, include_disabled=include_disabled
        ),
    )


def register(app: typer.Typer) -> None:
    app.add_typer(set_app, name="set")


@plugins_app.command("params")
def set_plugins_params(
    ctx: typer.Context,
    path: SetPathOption,
    device_index: DeviceIndexOption,
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    main: MainOption = False,
    available: Annotated[
        bool,
        typer.Option(
            "--available",
            help="Also load the installed plug-in and list every automatable parameter",
        ),
    ] = False,
    db: DbOption = None,
) -> None:
    def _run() -> dict[str, Any]:
        scope = _automation_scope(track_index, track_name, return_track_index, main)
        return list_plugin_parameters(
            load_live_set(path), scope, device_index, available=available, db=db
        )

    execute_command(
        ctx,
        command="set plugins params",
        args={
            "path": str(path),
            "device_index": device_index,
            "track_index": track_index,
            "track_name": track_name,
            "return_track_index": return_track_index,
            "main": main,
            "available": available,
            "db": str(db) if db is not None else None,
        },
        action=_run,
    )


@plugins_app.command("preset")
def set_plugins_preset(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    device_index: DeviceIndexOption,
    preset: Annotated[
        Path,
        typer.Option(
            "--preset",
            help="Preset file: .vstpreset (VST3), .fxp/.fxb (VST2) or .aupreset (AU)",
        ),
    ],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    main: MainOption = False,
) -> None:
    command = "set plugins preset"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        scope = _automation_scope(track_index, track_name, return_track_index, main)
        require_new_output(path, out)
        document = load_live_set(path)
        summary = load_plugin_preset(document, scope, device_index, preset)
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "device_index": device_index,
            "preset": str(preset),
            "track_index": track_index,
            "track_name": track_name,
            "return_track_index": return_track_index,
            "main": main,
        },
        action=_run,
    )


@plugins_app.command("configure")
def set_plugins_configure(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    device_index: DeviceIndexOption,
    parameter: Annotated[
        list[str],
        typer.Option(
            "--parameter",
            help="Plug-in parameter ID or exact name to expose in Live (repeatable)",
        ),
    ],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    main: MainOption = False,
    db: DbOption = None,
) -> None:
    command = "set plugins configure"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        scope = _automation_scope(track_index, track_name, return_track_index, main)
        require_new_output(path, out)
        document = load_live_set(path)
        summary = configure_plugin_parameters(document, scope, device_index, parameter, db=db)
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "device_index": device_index,
            "parameter": parameter,
            "track_index": track_index,
            "track_name": track_name,
            "return_track_index": return_track_index,
            "main": main,
            "db": str(db) if db is not None else None,
        },
        action=_run,
    )


def _target_scope(
    scope: AutomationScope,
    track_index: int | None,
    track_name: str | None,
    return_track_index: int | None,
    main: bool,
) -> AutomationScope:
    given = sum(
        (track_index is not None, track_name is not None, return_track_index is not None, main)
    )
    if given == 0:
        return scope
    if given > 1:
        raise invalid_argument(
            message="Pass at most one target track selector",
            hint=(
                "Use one of --target-track-index, --target-track-name, "
                "--target-return-track-index or --target-main."
            ),
        )
    if main:
        return AutomationScope("main")
    if return_track_index is not None:
        return AutomationScope("return", index=return_track_index)
    return AutomationScope("track", index=track_index, name=track_name)


@modulator_app.command("map")
def set_modulator_map(
    ctx: typer.Context,
    path: SetPathOption,
    out: Annotated[Path, typer.Option("--out", help="New Live Set (.als) path to write")],
    device_index: Annotated[
        int, typer.Option("--device-index", min=0, help="Top-level LFO device index")
    ],
    slot: Annotated[int, typer.Option("--slot", min=1, max=8, help="LFO map slot (1-8)")],
    target: Annotated[
        str,
        typer.Option(
            "--target",
            help=(
                "mixer.volume | mixer.pan | send.<index> | device.<index>.<ParameterTag> | "
                "device.<index>.param.<PluginParameterId>"
            ),
        ),
    ],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    main: MainOption = False,
    target_track_index: Annotated[
        int | None,
        typer.Option("--target-track-index", min=0, help="Target regular track index"),
    ] = None,
    target_track_name: Annotated[
        str | None, typer.Option("--target-track-name", help="Target track name")
    ] = None,
    target_return_track_index: Annotated[
        int | None,
        typer.Option("--target-return-track-index", min=0, help="Target return track index"),
    ] = None,
    target_main: Annotated[
        bool, typer.Option("--target-main", help="Target a parameter on the main track")
    ] = False,
) -> None:
    command = "set modulator map"

    def _run() -> dict[str, Any]:
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        scope = _automation_scope(track_index, track_name, return_track_index, main)
        target_scope = _target_scope(
            scope, target_track_index, target_track_name, target_return_track_index, target_main
        )
        require_new_output(path, out)
        document = load_live_set(path)
        summary = map_lfo(document, scope, device_index, slot, target_scope, target)
        save_live_set(document, out)
        return {"path": str(path), "out": str(out), **summary}

    execute_command(
        ctx,
        command=command,
        args={
            "path": str(path),
            "out": str(out),
            "device_index": device_index,
            "slot": slot,
            "target": target,
            "track_index": track_index,
            "track_name": track_name,
            "return_track_index": return_track_index,
            "main": main,
            "target_track_index": target_track_index,
            "target_track_name": target_track_name,
            "target_return_track_index": target_return_track_index,
            "target_main": target_main,
        },
        action=_run,
    )
