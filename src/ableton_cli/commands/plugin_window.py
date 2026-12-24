from __future__ import annotations

from typing import Annotated

import typer

from ..live_restart import DEFAULT_APP
from ..plugin_window import open_plugin_window, toggle_plugin_window
from ..runtime import execute_command, get_client, get_runtime
from ._validation import invalid_argument, require_device_index, require_track_index

plugin_window_app = typer.Typer(
    help="Plug-in window commands (wrench button and Live's Command+Option+P shortcut)",
    no_args_is_help=True,
)


_HEADLESS_PLUGIN_WINDOW_MSG = (
    "plugin-window requires a visible Live window and cannot run in --headless mode"
)
_HEADLESS_PLUGIN_WINDOW_HINT = (
    "Re-run without --headless, or use offline 'set plugins params/configure/preset'."
)


@plugin_window_app.command("toggle")
def plugin_window_toggle(
    ctx: typer.Context,
    device: Annotated[
        str,
        typer.Option("--device", help="Device name in the plug-in window title, such as Silk"),
    ],
    app: Annotated[
        str,
        typer.Option("--app", help="Live application name to bring to the front"),
    ] = DEFAULT_APP,
) -> None:
    """Open or close the plug-in window of the device selected in Live."""

    def _run() -> dict[str, object]:
        if get_runtime(ctx).headless:
            raise invalid_argument(
                message=_HEADLESS_PLUGIN_WINDOW_MSG,
                hint=_HEADLESS_PLUGIN_WINDOW_HINT,
            )
        return toggle_plugin_window(device, app=app)

    execute_command(
        ctx,
        command="plugin-window toggle",
        args={"device": device, "app": app},
        action=_run,
    )


@plugin_window_app.command("open")
def plugin_window_open(
    ctx: typer.Context,
    track_index: Annotated[int, typer.Option("--track-index", help="Track index (0-based)")],
    device_index: Annotated[
        int, typer.Option("--device-index", help="Device index (0-based) in the track chain")
    ],
    app: Annotated[
        str,
        typer.Option("--app", help="Live application name to bring to the front"),
    ] = DEFAULT_APP,
) -> None:
    """Open a device's plug-in window with its wrench button, also the first time."""

    def _run() -> dict[str, object]:
        if get_runtime(ctx).headless:
            raise invalid_argument(
                message=_HEADLESS_PLUGIN_WINDOW_MSG,
                hint=_HEADLESS_PLUGIN_WINDOW_HINT,
            )
        return open_plugin_window(
            get_client(ctx),
            require_track_index(track_index),
            require_device_index(device_index),
            app=app,
        )

    execute_command(
        ctx,
        command="plugin-window open",
        args={"track_index": track_index, "device_index": device_index, "app": app},
        action=_run,
    )


def register(app: typer.Typer) -> None:
    app.add_typer(plugin_window_app, name="plugin-window")
