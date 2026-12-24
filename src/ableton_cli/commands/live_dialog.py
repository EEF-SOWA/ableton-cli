from __future__ import annotations

import typer

from ..live_dialog import click_recover, read_live_dialog
from ..runtime import execute_command

live_dialog_app = typer.Typer(help="Live blocking-dialog commands", no_args_is_help=True)


def _status() -> dict[str, object]:
    dialog = read_live_dialog(strict=True)
    return {"dialog": dialog.to_dict() if dialog else None}


def _recover() -> dict[str, object]:
    return {"recovered": click_recover(), **_status()}


@live_dialog_app.command("status")
def live_dialog_status(ctx: typer.Context) -> None:
    execute_command(ctx, command="live-dialog status", args={}, action=_status)


@live_dialog_app.command("recover")
def live_dialog_recover(ctx: typer.Context) -> None:
    """Click Recover on Live's 'recover your work?' dialog (other dialogs are left alone)."""
    execute_command(ctx, command="live-dialog recover", args={}, action=_recover)


def register(app: typer.Typer) -> None:
    app.add_typer(live_dialog_app, name="live-dialog")
