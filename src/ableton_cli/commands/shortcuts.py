from __future__ import annotations

from typing import Annotated

import typer

from ..runtime import execute_command
from ..shortcuts import search_shortcuts


def _format_shortcuts(result: dict[str, object]) -> str:
    rows = result.get("shortcuts") or []
    if not rows:
        return "No shortcut matched."
    lines = [f"{row['action']}  ->  {row['mac']}  [{row['section']}]" for row in rows]
    if result.get("has_more"):
        lines.append(f"... {result['total_matches']} matches, raise --limit to see more.")
    return "\n".join(lines)


def register(app: typer.Typer) -> None:
    @app.command("shortcuts")
    def shortcuts(
        ctx: typer.Context,
        query: Annotated[
            str | None,
            typer.Option("--query", "-q", help="Match action text or key names"),
        ] = None,
        section: Annotated[
            str | None,
            typer.Option("--section", help="Match a manual section heading"),
        ] = None,
        limit: Annotated[
            int | None,
            typer.Option("--limit", min=1, help="Maximum rows to return"),
        ] = None,
    ) -> None:
        execute_command(
            ctx,
            command="shortcuts",
            args={"query": query, "section": section, "limit": limit},
            action=lambda: search_shortcuts(query=query, section=section, limit=limit),
            human_formatter=_format_shortcuts,
        )
