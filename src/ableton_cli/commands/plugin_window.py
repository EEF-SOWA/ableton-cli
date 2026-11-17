from __future__ import annotations

from typing import Annotated

import typer

from ..plugin_window import DEFAULT_APP, toggle_plugin_window
from ..runtime import execute_command

plugin_window_app = typer.Typer(
    help="Plug-in window commands (Live's Command+Option+P shortcut)",
    no_args_is_help=True,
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
    execute_command(
        ctx,
        command="plugin-window toggle",
        args={"device": device, "app": app},
        action=lambda: toggle_plugin_window(device, app=app),
    )


def register(app: typer.Typer) -> None:
    app.add_typer(plugin_window_app, name="plugin-window")
