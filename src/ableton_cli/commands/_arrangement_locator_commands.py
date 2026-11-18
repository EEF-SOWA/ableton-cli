from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

import typer

from ._arrangement_specs import ArrangementCommandSpec
from ._validation import require_non_empty_string, require_non_negative, require_non_negative_float

LOCATOR_LIST_SPEC = ArrangementCommandSpec(
    command_name="arrangement locator list",
    client_method="locators_list",
)

LOCATOR_ADD_SPEC = ArrangementCommandSpec(
    command_name="arrangement locator add",
    client_method="locator_add",
)

LOCATOR_DELETE_SPEC = ArrangementCommandSpec(
    command_name="arrangement locator delete",
    client_method="locator_delete",
)


def register_commands(
    locator_app: typer.Typer,
    *,
    run_client_command_spec: Callable[..., None],
) -> None:
    @locator_app.command("list")
    def arrangement_locator_list(ctx: typer.Context) -> None:
        run_client_command_spec(ctx, spec=LOCATOR_LIST_SPEC, args={})

    @locator_app.command("add")
    def arrangement_locator_add(
        ctx: typer.Context,
        time: Annotated[float, typer.Argument(help="Locator position in beats (>= 0)")],
        name: Annotated[str, typer.Argument(help="Locator name, e.g. Verse")],
    ) -> None:
        run_client_command_spec(
            ctx,
            spec=LOCATOR_ADD_SPEC,
            args={"time": time, "name": name},
            method_kwargs=lambda: {
                "time": require_non_negative_float(
                    "time", time, hint="Use a non-negative beat position."
                ),
                "name": require_non_empty_string(
                    "name", name, hint="Pass a non-empty locator name."
                ),
            },
        )

    @locator_app.command("delete")
    def arrangement_locator_delete(
        ctx: typer.Context,
        index: Annotated[int, typer.Argument(help="Locator index from 'locator list'")],
    ) -> None:
        run_client_command_spec(
            ctx,
            spec=LOCATOR_DELETE_SPEC,
            args={"index": index},
            method_kwargs=lambda: {
                "index": require_non_negative(
                    "index", index, hint="Use a valid index from 'arrangement locator list'."
                )
            },
        )
