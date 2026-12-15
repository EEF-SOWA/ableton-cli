from __future__ import annotations

from typing import Annotated

import typer

from ..errors import AppError
from ..live_dialog import UNSAVED_CHOICES
from ..live_restart import DEFAULT_APP
from ..live_set import hide_live, open_set, restart_set, save_set, start_set
from ..runtime import execute_command, get_client, get_runtime, require_writable
from ._validation import invalid_argument

live_set_app = typer.Typer(help="Save and open Live Sets (macOS)", no_args_is_help=True)

_UNSAVED_HELP = (
    "Answer Live's 'save changes?' dialog: save, discard (needs --yes), or fail (default: "
    "leave it and exit with an error)."
)


def _check_unsaved(unsaved: str, yes: bool) -> None:
    if unsaved not in UNSAVED_CHOICES:
        raise invalid_argument(
            message=f"--unsaved must be one of {', '.join(UNSAVED_CHOICES)}, got {unsaved!r}",
            hint="Use --unsaved save, --unsaved discard or --unsaved fail.",
        )
    if unsaved == "discard" and not yes:
        raise invalid_argument(
            message="--unsaved discard throws away unsaved changes and requires --yes.",
            hint="Add --yes to confirm, or save the open Set first.",
        )


def _make_ping(ctx: typer.Context):
    def _ping() -> bool:
        client = get_client(ctx)
        try:
            client.ping()
        except AppError:
            return False
        finally:
            # An open connection deadlocks Live while it loads a Set.
            client.transport.close()
        return True

    return _ping


@live_set_app.command("save")
def live_set_save(ctx: typer.Context) -> None:
    """Save the open Set to its own file (File > Save Live Set); notices are clicked away."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-set save")
        return save_set()

    execute_command(ctx, command="live-set save", args={}, action=_run)


@live_set_app.command("open")
def live_set_open(
    ctx: typer.Context,
    path: Annotated[str, typer.Argument(help="The .als file to open")],
    unsaved: Annotated[str, typer.Option("--unsaved", help=_UNSAVED_HELP)] = "fail",
    yes: Annotated[bool, typer.Option("--yes", help="Confirm --unsaved discard.")] = False,
) -> None:
    """Open an .als file in Live, answering its dialogs; lists every dialog it clicked."""

    def _run() -> dict[str, object]:
        confirmed = yes or get_runtime(ctx).confirm_destructive
        _check_unsaved(unsaved, confirmed)
        if unsaved != "fail":
            require_writable(ctx, "live-set open")
        kwargs = {"headless": True} if get_runtime(ctx).headless else {}
        return open_set(path, unsaved=unsaved, **kwargs)

    execute_command(
        ctx,
        command="live-set open",
        args={"path": path, "unsaved": unsaved, "yes": yes},
        action=_run,
    )


@live_set_app.command("restart")
def live_set_restart(
    ctx: typer.Context,
    save: Annotated[bool, typer.Option("--save", help="Save the open Set first.")] = False,
    path: Annotated[
        str | None,
        typer.Option("--path", help="The .als to reopen (default: the Set open now)."),
    ] = None,
    unsaved: Annotated[str, typer.Option("--unsaved", help=_UNSAVED_HELP)] = "fail",
    recover: Annotated[
        bool,
        typer.Option("--recover", help="Answer Yes to Live's crash-recovery dialog (default No)."),
    ] = False,
    app: Annotated[str, typer.Option("--live-app", help="Ableton Live application name.")] = (
        DEFAULT_APP
    ),
    yes: Annotated[bool, typer.Option("--yes", help="Confirm quitting Live.")] = False,
) -> None:
    """Quit and relaunch Live, answer its dialogs, reopen the Set and wait for ping. Needs --yes."""

    _ping = _make_ping(ctx)

    def _run() -> dict[str, object]:
        confirmed = yes or get_runtime(ctx).confirm_destructive
        if not confirmed:
            raise invalid_argument(
                message="live-set restart quits Live and requires --yes.",
                hint="Add --yes to confirm the Live restart.",
            )
        _check_unsaved(unsaved, confirmed)
        require_writable(ctx, "live-set restart")
        return restart_set(
            ping=_ping,
            save=save,
            path=path,
            unsaved=unsaved,
            recover=recover,
            app=app,
            headless=get_runtime(ctx).headless,
        )

    execute_command(
        ctx,
        command="live-set restart",
        args={
            "save": save,
            "path": path,
            "unsaved": unsaved,
            "recover": recover,
            "app": app,
            "yes": yes,
        },
        action=_run,
    )


@live_set_app.command("start")
def live_set_start(
    ctx: typer.Context,
    headless: Annotated[
        bool,
        typer.Option(
            "--headless",
            help="Launch and keep Live hidden in the background without stealing focus.",
        ),
    ] = False,
    path: Annotated[
        str | None,
        typer.Option("--path", help="Optional .als file to open once Live is ready."),
    ] = None,
    unsaved: Annotated[str, typer.Option("--unsaved", help=_UNSAVED_HELP)] = "fail",
    recover: Annotated[
        bool,
        typer.Option("--recover", help="Answer Yes to Live's crash-recovery dialog (default No)."),
    ] = False,
    app: Annotated[str, typer.Option("--live-app", help="Ableton Live application name.")] = (
        DEFAULT_APP
    ),
    yes: Annotated[bool, typer.Option("--yes", help="Confirm --unsaved discard.")] = False,
) -> None:
    """Start Ableton Live if needed, answer startup dialogs, and wait for Remote Script ping."""
    _ping = _make_ping(ctx)

    def _run() -> dict[str, object]:
        runtime = get_runtime(ctx)
        confirmed = yes or runtime.confirm_destructive
        _check_unsaved(unsaved, confirmed)
        require_writable(ctx, "live-set start")
        effective_headless = headless or runtime.headless
        return start_set(
            ping=_ping,
            path=path,
            unsaved=unsaved,
            recover=recover,
            app=app,
            headless=effective_headless,
        )

    execute_command(
        ctx,
        command="live-set start",
        args={
            "headless": headless,
            "path": path,
            "unsaved": unsaved,
            "recover": recover,
            "app": app,
            "yes": yes,
        },
        action=_run,
    )


@live_set_app.command("hide")
def live_set_hide(ctx: typer.Context) -> None:
    """Hide Ableton Live's windows in the background without quitting."""

    def _run() -> dict[str, object]:
        require_writable(ctx, "live-set hide")
        return hide_live()

    execute_command(ctx, command="live-set hide", args={}, action=_run)


def register(app: typer.Typer) -> None:
    app.add_typer(live_set_app, name="live-set")
