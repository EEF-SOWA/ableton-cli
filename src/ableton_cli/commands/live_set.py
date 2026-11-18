from __future__ import annotations

from typing import Annotated

import typer

from ..live_set import open_set, save_set
from ..runtime import execute_command

live_set_app = typer.Typer(help="Save and open Live Sets (macOS)", no_args_is_help=True)


@live_set_app.command("save")
def live_set_save(ctx: typer.Context) -> None:
    """Save the open Set to its own file (File > Save Live Set)."""
    execute_command(ctx, command="live-set save", args={}, action=save_set)


@live_set_app.command("open")
def live_set_open(
    ctx: typer.Context,
    path: Annotated[str, typer.Argument(help="The .als file to open")],
    discard_changes: Annotated[
        bool,
        typer.Option(
            "--discard-changes",
            help="Answer No when Live asks to save the open Set's changes. Requires --yes.",
        ),
    ] = False,
    yes: Annotated[bool, typer.Option("--yes", help="Confirm --discard-changes.")] = False,
) -> None:
    """Open an .als file in Live; a 'save changes?' dialog is left alone unless told otherwise."""

    def _run() -> dict[str, object]:
        if discard_changes and not yes:
            from ._validation import invalid_argument

            raise invalid_argument(
                message="--discard-changes throws away unsaved changes and requires --yes.",
                hint="Add --yes to confirm, or save the open Set first.",
            )
        return open_set(path, discard_changes=discard_changes)

    execute_command(
        ctx,
        command="live-set open",
        args={"path": path, "discard_changes": discard_changes, "yes": yes},
        action=_run,
    )


def register(app: typer.Typer) -> None:
    app.add_typer(live_set_app, name="live-set")
