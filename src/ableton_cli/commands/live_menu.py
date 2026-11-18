"""Group, ungroup, freeze, bounce and convert tracks through Live's menus (macOS only).

Brings Live to the front. `group` and `ungroup` also move the mouse pointer briefly.
"""

from __future__ import annotations

from typing import Annotated

import typer

from ..live_menu import bounce_track, clip_to_midi, freeze_track, group_tracks, ungroup_track
from ..runtime import execute_command, get_client
from ._validation import invalid_argument

live_menu_app = typer.Typer(
    help=(
        "Group, freeze, bounce and convert tracks via Live's menus "
        "(macOS; brings Live to the front)"
    ),
    no_args_is_help=True,
)


@live_menu_app.command("group")
def live_menu_group(
    ctx: typer.Context,
    first: Annotated[int, typer.Argument(help="First track index")],
    last: Annotated[int, typer.Argument(help="Last track index; may equal FIRST")],
) -> None:
    """Group a contiguous track range (Edit > Group Tracks). Moves the mouse pointer briefly."""
    execute_command(
        ctx,
        command="live-menu group",
        args={"first": first, "last": last},
        action=lambda: group_tracks(get_client(ctx), first, last),
    )


@live_menu_app.command("ungroup")
def live_menu_ungroup(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Group track index")],
) -> None:
    """Ungroup a group track (Edit > Ungroup Tracks). Moves the mouse pointer briefly."""
    execute_command(
        ctx,
        command="live-menu ungroup",
        args={"track": track},
        action=lambda: ungroup_track(get_client(ctx), track),
    )


@live_menu_app.command("freeze")
def live_menu_freeze(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Track index")],
) -> None:
    """Freeze a track (Edit > Freeze Track) and wait until Live reports it frozen."""
    execute_command(
        ctx,
        command="live-menu freeze",
        args={"track": track},
        action=lambda: freeze_track(get_client(ctx), track),
    )


@live_menu_app.command("bounce")
def live_menu_bounce(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Track index")],
    yes: Annotated[
        bool,
        typer.Option("--yes", help="Confirm: the track's devices and clips become audio."),
    ] = False,
) -> None:
    """Bounce a track in place (Edit > Bounce Track in Place). Requires --yes."""

    def _run() -> dict[str, object]:
        if not yes:
            raise invalid_argument(
                message="Bounce replaces the track's devices and clips with audio "
                "and requires --yes.",
                hint="Add --yes to confirm.",
            )
        return bounce_track(get_client(ctx), track)

    execute_command(ctx, command="live-menu bounce", args={"track": track, "yes": yes}, action=_run)


@live_menu_app.command("to-midi")
def live_menu_to_midi(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help="slice, melody, harmony or drums")],
    track: Annotated[int, typer.Argument(help="Audio track index")],
    clip: Annotated[int, typer.Argument(help="Clip slot index of the audio clip")],
) -> None:
    """Slice or convert an audio clip to a new MIDI track (Create menu)."""
    execute_command(
        ctx,
        command="live-menu to-midi",
        args={"kind": kind, "track": track, "clip": clip},
        action=lambda: clip_to_midi(get_client(ctx), kind, track, clip),
    )


def register(app: typer.Typer) -> None:
    app.add_typer(live_menu_app, name="live-menu")
