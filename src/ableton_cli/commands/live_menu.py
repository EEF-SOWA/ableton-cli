"""Group, ungroup, freeze, bounce, convert tracks and run any menu item through Live's menus
(macOS only).

Brings Live to the front. `group` and `ungroup` also move the mouse pointer briefly.
"""

from __future__ import annotations

from typing import Annotated

import typer

from ..live_menu import (
    bounce_track,
    clip_to_midi,
    flatten_track,
    freeze_track,
    group_tracks,
    list_menu_items,
    run_menu_item,
    unfreeze_track,
    ungroup_track,
)
from ..runtime import execute_command, get_client, get_runtime, require_writable
from ._validation import invalid_argument

live_menu_app = typer.Typer(
    help=(
        "Group, freeze, bounce and convert tracks, or run any Live menu item "
        "(macOS; brings Live to the front)"
    ),
    no_args_is_help=True,
)


def _headless_kw(ctx: typer.Context) -> dict[str, bool]:
    return {"headless": True} if get_runtime(ctx).headless else {}


@live_menu_app.command("group")
def live_menu_group(
    ctx: typer.Context,
    first: Annotated[int, typer.Argument(help="First track index")],
    last: Annotated[int, typer.Argument(help="Last track index; may equal FIRST")],
) -> None:
    """Group a contiguous track range (Edit > Group Tracks). Moves the mouse pointer briefly."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-menu group")
        return group_tracks(get_client(ctx), first, last, **_headless_kw(ctx))

    execute_command(
        ctx,
        command="live-menu group",
        args={"first": first, "last": last},
        action=_run,
    )


@live_menu_app.command("ungroup")
def live_menu_ungroup(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Group track index")],
) -> None:
    """Ungroup a group track (Edit > Ungroup Tracks). Moves the mouse pointer briefly."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-menu ungroup")
        return ungroup_track(get_client(ctx), track, **_headless_kw(ctx))

    execute_command(
        ctx,
        command="live-menu ungroup",
        args={"track": track},
        action=_run,
    )


@live_menu_app.command("freeze")
def live_menu_freeze(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Track index")],
) -> None:
    """Freeze a track (Edit > Freeze Track) and wait until Live reports it frozen."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-menu freeze")
        return freeze_track(get_client(ctx), track, **_headless_kw(ctx))

    execute_command(
        ctx,
        command="live-menu freeze",
        args={"track": track},
        action=_run,
    )


@live_menu_app.command("unfreeze")
def live_menu_unfreeze(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Frozen track index")],
) -> None:
    """Unfreeze a frozen track (Edit > Unfreeze Track) and wait until unfrozen."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-menu unfreeze")
        return unfreeze_track(get_client(ctx), track, **_headless_kw(ctx))

    execute_command(
        ctx,
        command="live-menu unfreeze",
        args={"track": track},
        action=_run,
    )


@live_menu_app.command("flatten")
def live_menu_flatten(
    ctx: typer.Context,
    track: Annotated[int, typer.Argument(help="Frozen track index")],
    yes: Annotated[
        bool,
        typer.Option("--yes", help="Confirm: replaces the frozen track's devices with audio."),
    ] = False,
) -> None:
    """Flatten a frozen track (Edit > Flatten; Live 12: Bounce Track in Place). Requires --yes."""

    def _run() -> dict[str, object]:
        if not (yes or get_runtime(ctx).confirm_destructive):
            raise invalid_argument(
                message="Flatten replaces the frozen track's devices and clips with audio "
                "and requires --yes.",
                hint="Add --yes to confirm.",
            )
        require_writable(ctx, "live-menu flatten")
        return flatten_track(get_client(ctx), track, **_headless_kw(ctx))

    execute_command(
        ctx, command="live-menu flatten", args={"track": track, "yes": yes}, action=_run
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
        if not (yes or get_runtime(ctx).confirm_destructive):
            raise invalid_argument(
                message="Bounce replaces the track's devices and clips with audio "
                "and requires --yes.",
                hint="Add --yes to confirm.",
            )
        require_writable(ctx, "live-menu bounce")
        return bounce_track(get_client(ctx), track, **_headless_kw(ctx))

    execute_command(ctx, command="live-menu bounce", args={"track": track, "yes": yes}, action=_run)


@live_menu_app.command("to-midi")
def live_menu_to_midi(
    ctx: typer.Context,
    kind: Annotated[str, typer.Argument(help="slice, melody, harmony or drums")],
    track: Annotated[int, typer.Argument(help="Audio track index")],
    clip: Annotated[int, typer.Argument(help="Clip slot index of the audio clip")],
) -> None:
    """Slice or convert an audio clip to a new MIDI track (Create menu)."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-menu to-midi")
        return clip_to_midi(get_client(ctx), kind, track, clip, **_headless_kw(ctx))

    execute_command(
        ctx,
        command="live-menu to-midi",
        args={"kind": kind, "track": track, "clip": clip},
        action=_run,
    )


@live_menu_app.command("list")
def live_menu_list(
    ctx: typer.Context,
    menu: Annotated[str | None, typer.Argument(help="Menu name, e.g. Edit; default all")] = None,
) -> None:
    """List Live's menu items (name, enabled) so `live-menu run` can reach them. Reads only."""
    execute_command(
        ctx,
        command="live-menu list",
        args={"menu": menu},
        action=lambda: list_menu_items(menu),
    )


@live_menu_app.command("run")
def live_menu_run(
    ctx: typer.Context,
    menu: Annotated[str, typer.Argument(help="Menu name, e.g. Edit")],
    item: Annotated[str, typer.Argument(help="Menu item name exactly as `live-menu list` shows")],
    track: Annotated[
        int | None,
        typer.Option("--track", help="Select this track's header first (menu acts on it)"),
    ] = None,
    yes: Annotated[
        bool,
        typer.Option("--yes", help="Confirm items that bounce, flatten or delete."),
    ] = False,
) -> None:
    """Click a Live menu item; fails if it is missing or greyed out. Moves the mouse pointer."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-menu run")
        confirmed = yes or get_runtime(ctx).confirm_destructive
        return run_menu_item(get_client(ctx), menu, item, track, confirmed, **_headless_kw(ctx))

    execute_command(
        ctx,
        command="live-menu run",
        args={"menu": menu, "item": item, "track": track, "yes": yes},
        action=_run,
    )


def register(app: typer.Typer) -> None:
    app.add_typer(live_menu_app, name="live-menu")
