from __future__ import annotations

import sys
from collections.abc import Callable
from pathlib import Path
from typing import Annotated, Any

import typer

from ..errors import AppError, ErrorDetailReason
from ..live_set import export_audio, new_set, save_set_as
from ..music_theory import root_pitch_class
from ..runtime import execute_command, get_client, get_runtime
from ..song_build import SongBuildError, compile_song_build_plan, load_song_spec
from ._client_command_runner import CommandSpec
from ._client_command_runner import run_client_command as run_client_command_shared
from ._client_command_runner import run_client_command_spec as run_client_command_spec_shared
from ._validation import invalid_argument, require_non_empty_string
from .live_set import _make_ping

song_app = typer.Typer(help="Song and session information", no_args_is_help=True)
song_export_app = typer.Typer(help="Song export commands", no_args_is_help=True)
song_scale_app = typer.Typer(help="Song scale commands", no_args_is_help=True)


SongCommandSpec = CommandSpec


SONG_INFO_SPEC = SongCommandSpec(
    command_name="song info",
    client_method="song_info",
)
SONG_NEW_SPEC = SongCommandSpec(
    command_name="song new",
    client_method="song_new",
)
SONG_UNDO_SPEC = SongCommandSpec(
    command_name="song undo",
    client_method="song_undo",
)
SONG_REDO_SPEC = SongCommandSpec(
    command_name="song redo",
    client_method="song_redo",
)
SONG_UNDO_STEP_SPEC = SongCommandSpec(
    command_name="song undo-step",
    client_method="song_undo_step",
)
SONG_CAPTURE_SPEC = SongCommandSpec(
    command_name="song capture",
    client_method="capture_and_insert_scene",
)
SONG_SAVE_SPEC = SongCommandSpec(
    command_name="song save",
    client_method="song_save",
)
SONG_SCALE_GET_SPEC = SongCommandSpec(
    command_name="song scale get",
    client_method="song_scale_get",
)
SONG_SCALE_SET_SPEC = SongCommandSpec(
    command_name="song scale set",
    client_method="song_scale_set",
)
SONG_EXPORT_AUDIO_SPEC = SongCommandSpec(
    command_name="song export audio",
    client_method="song_export_audio",
)


def run_client_command(
    ctx: typer.Context,
    *,
    command_name: str,
    args: dict[str, object],
    fn: Callable[[object], dict[str, object]],
) -> None:
    run_client_command_shared(
        ctx,
        command_name=command_name,
        args=args,
        fn=fn,
        get_client_fn=get_client,
        execute_command_fn=execute_command,
    )


def run_client_command_spec(
    ctx: typer.Context,
    *,
    spec: SongCommandSpec,
    args: dict[str, object],
    method_kwargs: dict[str, object] | Callable[[], dict[str, object]] | None = None,
) -> None:
    run_client_command_spec_shared(
        ctx,
        spec=spec,
        args=args,
        method_kwargs=method_kwargs,
        get_client_fn=get_client,
        execute_command_fn=execute_command,
    )


@song_app.command("info")
def song_info(ctx: typer.Context) -> None:
    run_client_command_spec(
        ctx,
        spec=SONG_INFO_SPEC,
        args={},
    )


def _with_gui_fallback(
    ctx: typer.Context,
    remote: Callable[[Any], dict[str, object]],
    gui: Callable[[], dict[str, object]],
) -> Callable[[Any], dict[str, object]]:
    """Call the Remote Script; only when Live's API lacks the method, use Live's own menus."""

    def _run(client: Any) -> dict[str, object]:
        try:
            return remote(client)
        except AppError as error:
            reason = error.details.get("reason")
            if (
                reason != ErrorDetailReason.NOT_SUPPORTED_BY_LIVE_API.value
                or get_runtime(ctx).headless
                or sys.platform != "darwin"
            ):
                raise
        # An open connection deadlocks Live while it loads or saves a Set.
        client.transport.close()
        return gui()

    return _run


@song_app.command("new")
def song_new(ctx: typer.Context) -> None:
    run_client_command(
        ctx,
        command_name=SONG_NEW_SPEC.command_name,
        args={},
        fn=_with_gui_fallback(
            ctx,
            lambda client: client.song_new(),
            lambda: new_set(ping=_make_ping(ctx)),
        ),
    )


@song_app.command("undo")
def song_undo(ctx: typer.Context) -> None:
    run_client_command_spec(
        ctx,
        spec=SONG_UNDO_SPEC,
        args={},
    )


@song_app.command("undo-step")
def song_undo_step(
    ctx: typer.Context,
    action: Annotated[str, typer.Argument(help="begin or end")],
) -> None:
    """Group the changes between begin and end into one Live undo step."""
    run_client_command_spec(
        ctx,
        spec=SONG_UNDO_STEP_SPEC,
        args={"action": action},
        method_kwargs={"action": action},
    )


@song_app.command("redo")
def song_redo(ctx: typer.Context) -> None:
    run_client_command_spec(
        ctx,
        spec=SONG_REDO_SPEC,
        args={},
    )


@song_app.command("save")
def song_save(
    ctx: typer.Context,
    path: Annotated[str, typer.Option("--path", help="Destination .als path")],
) -> None:
    def _run(client: Any) -> dict[str, object]:
        valid_path = require_non_empty_string(
            "path",
            path,
            hint="Pass a non-empty --path for the destination .als file.",
        )
        return _with_gui_fallback(
            ctx,
            lambda remote: remote.song_save(path=valid_path),
            lambda: save_set_as(valid_path),
        )(client)

    run_client_command(
        ctx,
        command_name=SONG_SAVE_SPEC.command_name,
        args={"path": path},
        fn=_run,
    )


@song_export_app.command("audio")
def song_export_audio(
    ctx: typer.Context,
    path: Annotated[str, typer.Option("--path", help="Destination audio path (for example .wav)")],
) -> None:
    def _run(client: Any) -> dict[str, object]:
        valid_path = require_non_empty_string(
            "path",
            path,
            hint="Pass a non-empty --path for exported audio.",
        )
        return _with_gui_fallback(
            ctx,
            lambda remote: remote.song_export_audio(path=valid_path),
            lambda: export_audio(valid_path, ping=_make_ping(ctx)),
        )(client)

    run_client_command(
        ctx,
        command_name=SONG_EXPORT_AUDIO_SPEC.command_name,
        args={"path": path},
        fn=_run,
    )


def _parse_root_note(root: str) -> int:
    stripped = root.strip()
    if stripped.lstrip("-").isdigit():
        value = int(stripped)
        if not 0 <= value <= 11:
            raise invalid_argument(
                message=f"root must be 0..11 or a note name, got {root}",
                hint="Use a pitch class 0..11 (0 = C) or a note name such as C, F#, Bb.",
            )
        return value
    try:
        return root_pitch_class(stripped)
    except ValueError as exc:
        raise invalid_argument(
            message=f"Unknown root note: {root}",
            hint="Use a pitch class 0..11 (0 = C) or a note name such as C, F#, Bb.",
        ) from exc


@song_scale_app.command("get")
def song_scale_get(ctx: typer.Context) -> None:
    """Read the Set's root note, scale name and Scale Mode."""
    run_client_command_spec(ctx, spec=SONG_SCALE_GET_SPEC, args={})


@song_scale_app.command("set")
def song_scale_set(
    ctx: typer.Context,
    root: Annotated[
        str | None, typer.Option("--root", help="Root note: 0..11 or a name like C, F#, Bb")
    ] = None,
    name: Annotated[
        str | None, typer.Option("--name", help="Scale name as shown in Live, e.g. Minor")
    ] = None,
    mode: Annotated[
        bool | None, typer.Option("--mode/--no-mode", help="Turn Scale Mode on or off")
    ] = None,
) -> None:
    """Change the Set's scale, which scale-aware devices such as Auto Shift can follow."""

    def _method_kwargs() -> dict[str, object]:
        if root is None and name is None and mode is None:
            raise invalid_argument(
                message="song scale set requires at least one of --root, --name, --mode",
                hint="Pass the scale fields to change.",
            )
        scale_name = (
            None
            if name is None
            else require_non_empty_string("name", name, hint="Pass a non-empty scale name.")
        )
        return {
            "root_note": None if root is None else _parse_root_note(root),
            "scale_name": scale_name,
            "scale_mode": mode,
        }

    run_client_command_spec(
        ctx,
        spec=SONG_SCALE_SET_SPEC,
        args={"root": root, "name": name, "mode": mode},
        method_kwargs=_method_kwargs,
    )


@song_app.command("capture")
def song_capture(ctx: typer.Context) -> None:
    run_client_command_spec(
        ctx,
        spec=SONG_CAPTURE_SPEC,
        args={},
    )


@song_app.command("build")
def song_build(
    ctx: typer.Context,
    spec: Annotated[Path, typer.Argument(help="Path to JSON or TOML song spec")],
    plan: Annotated[
        bool, typer.Option("--plan", help="Return compiled diff without applying")
    ] = False,
) -> None:
    def _run() -> dict[str, object]:
        try:
            loaded = load_song_spec(spec)
        except SongBuildError as exc:
            raise invalid_argument(
                message=str(exc), hint="Pass a valid JSON or TOML song spec."
            ) from exc
        client = get_client(ctx)
        snapshot = dict(client.session_snapshot())
        occupied: dict[int, frozenset[int]] = {}
        devices_by_track: dict[int, list[object]] = {}
        for track in snapshot.get("tracks_detail") or []:
            devices_by_track[int(track["index"])] = list(track.get("devices") or [])
            clip_indices = frozenset(int(clip["index"]) for clip in track.get("clips") or [])
            if clip_indices:
                occupied[int(track["index"])] = clip_indices

        def _read_clip_state(track: int, clip: int) -> dict[str, object] | None:
            # Only called for occupied slots; read errors propagate so a timeout is not "non-MIDI".
            props = client.clip_props_get(track, clip)
            if props.get("is_midi_clip") is False:
                return None
            payload = client.get_clip_notes(track, clip, None, None, None)
            return {
                "length": props["length"],
                "loop_start": props.get("loop_start"),
                "notes": list(payload["notes"]),
            }

        # tracks_list rows carry no devices; without them every apply reloads the instrument.
        tracks_payload = {
            **snapshot["tracks_list"],
            "tracks": [
                {**row, "devices": devices_by_track.get(int(row["index"]), [])}
                for row in snapshot["tracks_list"].get("tracks") or []
            ],
        }
        try:
            built = compile_song_build_plan(
                loaded,
                song_info=snapshot["song_info"],
                tracks_payload=tracks_payload,
                scenes_payload=snapshot["scenes_list"],
                scale_payload=client.song_scale_get(),
                occupied_clips=occupied,
                clip_notes_reader=_read_clip_state,
            )
        except SongBuildError as exc:
            raise invalid_argument(
                message=str(exc), hint="Check tracks, scenes, and clips in spec."
            ) from exc
        if plan or built["in_sync"]:
            return {"spec": str(spec), "applied": False, **built}
        batch = client.execute_batch(built["steps"])
        return {"spec": str(spec), "applied": True, **built, "batch": batch}

    execute_command(
        ctx,
        command="song build",
        args={"spec": str(spec), "plan": plan},
        action=_run,
    )


song_app.add_typer(song_export_app, name="export")
song_app.add_typer(song_scale_app, name="scale")


def register(app: typer.Typer) -> None:
    app.add_typer(song_app, name="song")
