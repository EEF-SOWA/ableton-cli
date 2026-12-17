from __future__ import annotations

from collections.abc import Callable
from typing import Annotated, Any

import typer

from ..errors import AppError
from ..live_ax import cue_routing_get, cue_routing_set, gui_fallback_allowed
from ..mix_audit import (
    DEFAULT_TOLERANCE,
    UNITY_VOLUME,
    MixAuditError,
    audit_mix,
    validate_reference,
)
from ..runtime import execute_command, get_client, get_runtime
from ._track_shared import PanningValueArgument, VolumeValueArgument
from ._validation import invalid_argument, require_non_empty_string

MIXER_ROUTING_HINT = "Use one of the exact routing names returned by mixer cue-routing get."

mixer_app = typer.Typer(help="Mixer and cue commands", no_args_is_help=True)
crossfader_app = typer.Typer(help="Crossfader commands", no_args_is_help=True)
cue_volume_app = typer.Typer(help="Cue volume commands", no_args_is_help=True)
cue_routing_app = typer.Typer(help="Cue routing commands", no_args_is_help=True)


def _run_read_command(ctx: typer.Context, *, command_name: str, fn_name: str) -> None:
    execute_command(
        ctx,
        command=command_name,
        args={},
        action=lambda: getattr(get_client(ctx), fn_name)(),
    )


def _run_value_command(
    ctx: typer.Context,
    *,
    command_name: str,
    args: dict[str, object],
    fn,
) -> None:
    execute_command(
        ctx,
        command=command_name,
        args=args,
        action=lambda: fn(get_client(ctx)),
    )


@crossfader_app.command("get")
def mixer_crossfader_get(ctx: typer.Context) -> None:
    _run_read_command(ctx, command_name="mixer crossfader get", fn_name="mixer_crossfader_get")


@crossfader_app.command("set")
def mixer_crossfader_set(
    ctx: typer.Context,
    value: PanningValueArgument,
) -> None:
    _run_value_command(
        ctx,
        command_name="mixer crossfader set",
        args={"value": value},
        fn=lambda client: client.mixer_crossfader_set(value),
    )


@cue_volume_app.command("get")
def mixer_cue_volume_get(ctx: typer.Context) -> None:
    _run_read_command(ctx, command_name="mixer cue-volume get", fn_name="mixer_cue_volume_get")


@cue_volume_app.command("set")
def mixer_cue_volume_set(
    ctx: typer.Context,
    value: VolumeValueArgument,
) -> None:
    _run_value_command(
        ctx,
        command_name="mixer cue-volume set",
        args={"value": value},
        fn=lambda client: client.mixer_cue_volume_set(value),
    )


def _run_cue_routing_command(
    ctx: typer.Context,
    *,
    command_name: str,
    args: dict[str, object],
    remote: Callable[[Any], dict[str, Any]],
    gui: Callable[[Any], dict[str, Any]],
) -> None:
    def _run() -> dict[str, Any]:
        client = get_client(ctx)
        try:
            return remote(client)
        except AppError as error:
            # Live 12.4 has no song.cue_routing: use the Cue Out chooser in Live's window.
            if not gui_fallback_allowed(error, headless=get_runtime(ctx).headless):
                raise
            return gui(client)

    execute_command(ctx, command=command_name, args=args, action=_run)


@cue_routing_app.command("get")
def mixer_cue_routing_get(ctx: typer.Context) -> None:
    _run_cue_routing_command(
        ctx,
        command_name="mixer cue-routing get",
        args={},
        remote=lambda client: client.mixer_cue_routing_get(),
        gui=cue_routing_get,
    )


@cue_routing_app.command("set")
def mixer_cue_routing_set(
    ctx: typer.Context,
    routing: Annotated[str, typer.Argument(help="Cue routing name")],
) -> None:
    valid_routing = require_non_empty_string("routing", routing, hint=MIXER_ROUTING_HINT)
    _run_cue_routing_command(
        ctx,
        command_name="mixer cue-routing set",
        args={"routing": valid_routing},
        remote=lambda client: client.mixer_cue_routing_set(valid_routing),
        gui=lambda client: cue_routing_set(client, valid_routing),
    )


mixer_app.add_typer(crossfader_app, name="crossfader")
mixer_app.add_typer(cue_volume_app, name="cue-volume")
mixer_app.add_typer(cue_routing_app, name="cue-routing")


@mixer_app.command("audit")
def mixer_audit(
    ctx: typer.Context,
    unity_volume: Annotated[
        float,
        typer.Option(
            "--unity-volume",
            help="Fader value treated as 0 dB (Live's default 0 dB position is 0.85)",
        ),
    ] = UNITY_VOLUME,
    tolerance: Annotated[
        float,
        typer.Option("--tolerance", help="Fader distance from the reference treated as on it"),
    ] = DEFAULT_TOLERANCE,
) -> None:
    def _run() -> dict[str, object]:
        try:
            validate_reference(unity_volume, tolerance)
            return audit_mix(
                get_client(ctx).mixer_audit(),
                unity_volume=unity_volume,
                tolerance=tolerance,
            )
        except MixAuditError as exc:
            raise invalid_argument(
                message=str(exc),
                hint="Pass --unity-volume and --tolerance in [0.0, 1.0].",
            ) from exc

    execute_command(
        ctx,
        command="mixer audit",
        args={"unity_volume": unity_volume, "tolerance": tolerance},
        action=_run,
        human_formatter=_format_mix_audit,
    )


def _format_mix_audit(result: dict[str, object]) -> str:
    summary = result.get("summary") or {}
    findings = result.get("findings") or []
    lines = [
        "mixer audit: {tracks} tracks, {returns} returns, {findings} findings "
        "({errors} errors, {warnings} warnings, {infos} info)".format(
            tracks=summary.get("track_count", 0),
            returns=summary.get("return_track_count", 0),
            findings=summary.get("finding_count", 0),
            errors=summary.get("error_count", 0),
            warnings=summary.get("warning_count", 0),
            infos=summary.get("info_count", 0),
        )
    ]
    for finding in findings:
        lines.append(
            "  {severity:<7} {code:<20} {message}".format(
                severity=str(finding.get("severity", "")).upper(),
                code=finding.get("code", ""),
                message=finding.get("message", ""),
            )
        )
    return "\n".join(lines)


def register(app: typer.Typer) -> None:
    app.add_typer(mixer_app, name="mixer")
