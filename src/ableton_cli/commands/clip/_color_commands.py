from __future__ import annotations

from typing import Annotated

import typer

from .._params import ClipArgument, TrackArgument
from .._validation import invalid_argument
from ._shared import execute_clip_command, resolve_client, validate_track_and_clip

_MAX_COLOR = 0xFFFFFF


def register_color_commands(color_app: typer.Typer) -> None:
    color_app.command("get")(clip_color_get)
    color_app.command("set")(clip_color_set)


def clip_color_get(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        return resolve_client(ctx).clip_color_get(valid_track, valid_clip)

    execute_clip_command(
        ctx,
        command="clip color get",
        args={"track": track, "clip": clip},
        action=_run,
    )


def clip_color_set(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    color: Annotated[int, typer.Argument(help="24-bit RGB color, 0 to 16777215")],
) -> None:
    def _run() -> dict[str, object]:
        if color < 0 or color > _MAX_COLOR:
            raise invalid_argument(
                message=f"color must be between 0 and {_MAX_COLOR}, got {color}",
                hint="Pass a 24-bit RGB value such as 16711680 for red.",
            )
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        return resolve_client(ctx).clip_color_set(valid_track, valid_clip, color)

    execute_clip_command(
        ctx,
        command="clip color set",
        args={"track": track, "clip": clip, "color": color},
        action=_run,
    )
