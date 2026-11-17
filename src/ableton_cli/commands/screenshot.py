from __future__ import annotations

from pathlib import Path
from typing import Annotated

import typer

from ..runtime import execute_command
from ..screenshot import capture_screenshot


def register(app: typer.Typer) -> None:
    @app.command("screenshot")
    def screenshot(
        ctx: typer.Context,
        path: Annotated[
            Path | None,
            typer.Option("--path", help="Output PNG path (default: a temp file)"),
        ] = None,
        region: Annotated[
            str | None,
            typer.Option("--region", help="Capture region as x,y,w,h"),
        ] = None,
        window: Annotated[
            str | None,
            typer.Option(
                "--window",
                help="Capture one window whose title or owner contains this text",
            ),
        ] = None,
    ) -> None:
        execute_command(
            ctx,
            command="screenshot",
            args={"path": str(path) if path else None, "region": region, "window": window},
            action=lambda: capture_screenshot(path=path, region=region, window=window),
        )
