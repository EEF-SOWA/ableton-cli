from __future__ import annotations

import time
from collections.abc import Callable
from typing import Annotated

import typer

from ..device_profiles import DeviceProfileError, profile_path, resolve_alias, save_alias
from ..errors import AppError, ErrorCode, ExitCode, read_only_violation
from ..refs import (
    DeviceIndexOption,
    DeviceNameOption,
    DeviceQueryOption,
    DeviceStableRefOption,
    MainTrackOption,
    ParameterIndexOption,
    ParameterKeyOption,
    ParameterNameOption,
    ParameterQueryOption,
    ParameterStableRefOption,
    ReturnTrackIndexOption,
    ReturnTrackNameOption,
    SelectedDeviceOption,
    SelectedTrackOption,
    TrackIndexOption,
    TrackNameOption,
    TrackQueryOption,
    TrackStableRefOption,
    build_device_ref,
    build_device_track_ref,
    build_parameter_ref,
)
from ..runtime import execute_command, get_client, get_runtime
from ._client_command_runner import CommandSpec
from ._client_command_runner import run_client_command as run_client_command_shared
from ._client_command_runner import run_client_command_spec as run_client_command_spec_shared
from ._validation import invalid_argument

device_app = typer.Typer(help="Device commands", no_args_is_help=True)
parameter_app = typer.Typer(help="Device parameter commands", no_args_is_help=True)
chains_app = typer.Typer(help="Rack chain commands", no_args_is_help=True)
macro_app = typer.Typer(help="Rack macro commands", no_args_is_help=True)
parameters_app = typer.Typer(help="Device parameter listing", no_args_is_help=True)
active_app = typer.Typer(help="Device on/off commands", no_args_is_help=True)
preset_app = typer.Typer(help="Plug-in preset commands", no_args_is_help=True)
sidechain_app = typer.Typer(help="Compressor sidechain routing commands", no_args_is_help=True)


DeviceCommandSpec = CommandSpec


DEVICE_PARAMETER_SET_SPEC = DeviceCommandSpec(
    command_name="device parameter set",
    client_method="set_device_parameter",
)


def _alias_parameter_ref(
    ctx: typer.Context,
    track_ref: dict[str, object],
    device_ref: dict[str, object],
    parameter_alias: str,
) -> dict[str, object]:
    try:
        entry = resolve_alias(parameter_alias)
    except DeviceProfileError as exc:
        raise invalid_argument(
            message=str(exc),
            hint="Run 'device learn --name <alias>' first, or check the profile file.",
        ) from exc
    listing = get_client(ctx).device_parameters_list(track_ref, device_ref)
    _require_alias_device(parameter_alias, entry, listing)
    match = next(
        (
            item
            for item in listing.get("parameters", [])
            if str(item.get("name")) == entry["parameter_name"]
        ),
        None,
    )
    if match is None:
        raise invalid_argument(
            message=(
                f"alias {parameter_alias!r} points to {entry['parameter_name']!r}, "
                "which this device no longer exposes"
            ),
            hint="Re-learn the alias with 'device learn --name ...'.",
        )
    return build_parameter_ref(
        parameter_index=None,
        parameter_name=str(match["name"]),
        parameter_query=None,
        parameter_key=None,
        parameter_ref=None,
    )


def _require_alias_device(
    parameter_alias: str,
    entry: dict[str, object],
    listing: dict[str, object],
) -> None:
    actual_device = str(listing.get("device_name", ""))
    actual_class = str(listing.get("class_name", ""))
    if actual_device == entry["device_name"] and actual_class == entry["class_name"]:
        return
    raise invalid_argument(
        message=(
            f"alias {parameter_alias!r} was learned on "
            f"{entry['device_name']!r} ({entry['class_name']}), but this device is "
            f"{actual_device!r} ({actual_class})"
        ),
        hint="Re-learn the alias on this device, or pass an explicit parameter selector.",
    )


_PARAMETER_ALIAS_PREFIX = "alias:"


def _alias_from_parameter_name(parameter_name: str | None) -> str | None:
    if parameter_name is None:
        return None
    stripped = parameter_name.strip()
    if not stripped.startswith(_PARAMETER_ALIAS_PREFIX):
        return None
    alias = stripped[len(_PARAMETER_ALIAS_PREFIX) :].strip()
    if not alias:
        raise invalid_argument(
            message="alias name must not be empty",
            hint="Use --parameter-name alias:<name> with a name saved by 'device learn'.",
        )
    return alias


def _parameter_ref(
    ctx: typer.Context,
    track_ref: dict[str, object],
    device_ref: dict[str, object],
    *,
    parameter_index: int | None,
    parameter_name: str | None,
    parameter_query: str | None,
    parameter_key: str | None,
    parameter_ref: str | None,
) -> dict[str, object]:
    alias = _alias_from_parameter_name(parameter_name)
    selectors = {
        "parameter_index": parameter_index,
        "parameter_name": parameter_name,
        "parameter_query": parameter_query,
        "parameter_key": parameter_key,
        "parameter_ref": parameter_ref,
    }
    if alias is None:
        return build_parameter_ref(**selectors)
    provided = [
        name for name, value in selectors.items() if name != "parameter_name" and value is not None
    ]
    if provided:
        raise invalid_argument(
            message=(
                f"--parameter-name alias:<name> cannot be combined with "
                f"--{provided[0].replace('_', '-')}"
            ),
            hint="Pass only --parameter-name alias:<name> when using an alias.",
        )
    return _alias_parameter_ref(ctx, track_ref, device_ref, alias)


def run_client_command(
    ctx: typer.Context,
    *,
    command_name: str,
    args: dict[str, object],
    fn: Callable[[object], dict[str, object]],
    resolved_args: Callable[[], dict[str, object]] | None = None,
) -> None:
    run_client_command_shared(
        ctx,
        command_name=command_name,
        args=args,
        fn=fn,
        get_client_fn=get_client,
        execute_command_fn=execute_command,
        resolved_args=resolved_args,
    )


def run_client_command_spec(
    ctx: typer.Context,
    *,
    spec: DeviceCommandSpec,
    args: dict[str, object],
    method_kwargs: dict[str, object] | Callable[[], dict[str, object]] | None = None,
    resolved_args: Callable[[], dict[str, object]] | None = None,
) -> None:
    run_client_command_spec_shared(
        ctx,
        spec=spec,
        args=args,
        method_kwargs=method_kwargs,
        get_client_fn=get_client,
        execute_command_fn=execute_command,
        resolved_args=resolved_args,
    )


@parameter_app.command("set")
def set_device_parameter(
    ctx: typer.Context,
    value: Annotated[float, typer.Argument(help="Target parameter value")],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
    parameter_index: ParameterIndexOption = None,
    parameter_name: ParameterNameOption = None,
    parameter_query: ParameterQueryOption = None,
    parameter_key: ParameterKeyOption = None,
    parameter_ref: ParameterStableRefOption = None,
) -> None:
    """Set a parameter value; --parameter-name alias:<name> reuses a learned alias."""
    resolved_cache: list[tuple[dict[str, object], dict[str, object], dict[str, object]]] = []

    def _resolved_refs() -> tuple[dict[str, object], dict[str, object], dict[str, object]]:
        if resolved_cache:
            return resolved_cache[0]
        resolved_track_ref = build_device_track_ref(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
        )
        resolved_device_ref = build_device_ref(
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        )
        resolved_parameter_ref = _parameter_ref(
            ctx,
            resolved_track_ref,
            resolved_device_ref,
            parameter_index=parameter_index,
            parameter_name=parameter_name,
            parameter_query=parameter_query,
            parameter_key=parameter_key,
            parameter_ref=parameter_ref,
        )
        resolved_cache.append((resolved_track_ref, resolved_device_ref, resolved_parameter_ref))
        return resolved_cache[0]

    def _method_kwargs() -> dict[str, object]:
        resolved_track_ref, resolved_device_ref, resolved_parameter_ref = _resolved_refs()
        return {
            "track_ref": resolved_track_ref,
            "device_ref": resolved_device_ref,
            "parameter_ref": resolved_parameter_ref,
            "value": value,
        }

    run_client_command_spec(
        ctx,
        spec=DEVICE_PARAMETER_SET_SPEC,
        args={
            "track_ref": None,
            "device_ref": None,
            "parameter_ref": None,
            "value": value,
        },
        method_kwargs=_method_kwargs,
        resolved_args=lambda: {
            "track_ref": _resolved_refs()[0],
            "device_ref": _resolved_refs()[1],
            "parameter_ref": _resolved_refs()[2],
            "value": value,
        },
    )


DEVICE_CHAINS_LIST_SPEC = DeviceCommandSpec(
    command_name="device chains list",
    client_method="device_chains_list",
)

DEVICE_MACRO_LIST_SPEC = DeviceCommandSpec(
    command_name="device macro list",
    client_method="device_macro_list",
)

DEVICE_MACRO_SET_SPEC = DeviceCommandSpec(
    command_name="device macro set",
    client_method="device_macro_set",
)


def _device_target_refs(
    *,
    track_index: int | None,
    track_name: str | None,
    selected_track: bool,
    track_query: str | None,
    track_ref: str | None,
    return_track_index: int | None,
    return_track_name: str | None,
    main: bool,
    device_index: int | None,
    device_name: str | None,
    selected_device: bool,
    device_query: str | None,
    device_ref: str | None,
) -> tuple[dict[str, object], dict[str, object]]:
    return (
        build_device_track_ref(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
        ),
        build_device_ref(
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
    )


def _run_device_target_command(
    ctx: typer.Context,
    *,
    spec: DeviceCommandSpec,
    refs: Callable[[], tuple[dict[str, object], dict[str, object]]],
    extra: dict[str, object] | None = None,
) -> None:
    """Run a command addressed by track+device selectors plus plain arguments."""
    extra_args = dict(extra or {})

    def _resolved() -> dict[str, object]:
        resolved_track_ref, resolved_device_ref = refs()
        return {"track_ref": resolved_track_ref, "device_ref": resolved_device_ref, **extra_args}

    run_client_command_spec(
        ctx,
        spec=spec,
        args={"track_ref": None, "device_ref": None, **extra_args},
        method_kwargs=_resolved,
        resolved_args=_resolved,
    )


def _register_device_target_command(
    app: typer.Typer,
    name: str,
    *,
    spec: DeviceCommandSpec,
    help_text: str | None = None,
) -> None:
    """Register a command whose only arguments are the track and device selectors."""

    @app.command(name, help=help_text)
    def _command(
        ctx: typer.Context,
        track_index: TrackIndexOption = None,
        track_name: TrackNameOption = None,
        selected_track: SelectedTrackOption = False,
        track_query: TrackQueryOption = None,
        track_ref: TrackStableRefOption = None,
        return_track_index: ReturnTrackIndexOption = None,
        return_track_name: ReturnTrackNameOption = None,
        main: MainTrackOption = False,
        device_index: DeviceIndexOption = None,
        device_name: DeviceNameOption = None,
        selected_device: SelectedDeviceOption = False,
        device_query: DeviceQueryOption = None,
        device_ref: DeviceStableRefOption = None,
    ) -> None:
        _run_device_target_command(
            ctx,
            spec=spec,
            refs=lambda: _device_target_refs(
                track_index=track_index,
                track_name=track_name,
                selected_track=selected_track,
                track_query=track_query,
                track_ref=track_ref,
                return_track_index=return_track_index,
                return_track_name=return_track_name,
                main=main,
                device_index=device_index,
                device_name=device_name,
                selected_device=selected_device,
                device_query=device_query,
                device_ref=device_ref,
            ),
        )


_register_device_target_command(
    chains_app,
    "list",
    spec=DEVICE_CHAINS_LIST_SPEC,
)


_register_device_target_command(
    macro_app,
    "list",
    spec=DEVICE_MACRO_LIST_SPEC,
)


@macro_app.command("set")
def device_macro_set(
    ctx: typer.Context,
    macro_index: Annotated[int, typer.Argument(help="Macro index (0-based)")],
    value: Annotated[float, typer.Argument(help="Target macro value")],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
) -> None:
    _run_device_target_command(
        ctx,
        spec=DEVICE_MACRO_SET_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        extra={"macro_index": macro_index, "value": value},
    )


def _run_device_parameter_command(
    ctx: typer.Context,
    *,
    spec: DeviceCommandSpec,
    refs: Callable[[], tuple[dict[str, object], dict[str, object]]],
    parameter_ref: Callable[[], dict[str, object]],
    extra: dict[str, object],
) -> None:
    """Run a command addressed by track+device+parameter selectors."""
    resolved_cache: list[dict[str, object]] = []

    def _resolved() -> dict[str, object]:
        if resolved_cache:
            return resolved_cache[0]
        resolved_track_ref, resolved_device_ref = refs()
        payload = {
            "track_ref": resolved_track_ref,
            "device_ref": resolved_device_ref,
            "parameter_ref": parameter_ref(resolved_track_ref, resolved_device_ref),
            **extra,
        }
        resolved_cache.append(payload)
        return payload

    run_client_command_spec(
        ctx,
        spec=spec,
        args={"track_ref": None, "device_ref": None, "parameter_ref": None, **extra},
        method_kwargs=_resolved,
        resolved_args=_resolved,
    )


DEVICE_PARAMETERS_LIST_SPEC = DeviceCommandSpec(
    command_name="device parameters list", client_method="device_parameters_list"
)
DEVICE_PARAMETER_SELECT_SPEC = DeviceCommandSpec(
    command_name="device parameter select", client_method="device_parameter_select"
)
DEVICE_PARAMETER_SET_DISPLAY_SPEC = DeviceCommandSpec(
    command_name="device parameter set-display", client_method="device_parameter_display_set"
)
DEVICE_ACTIVE_GET_SPEC = DeviceCommandSpec(
    command_name="device active get", client_method="device_active_get"
)
DEVICE_ACTIVE_SET_SPEC = DeviceCommandSpec(
    command_name="device active set", client_method="device_active_set"
)
DEVICE_PRESET_LIST_SPEC = DeviceCommandSpec(
    command_name="device preset list", client_method="device_preset_list"
)
DEVICE_PRESET_SET_SPEC = DeviceCommandSpec(
    command_name="device preset set", client_method="device_preset_set"
)
DEVICE_SIDECHAIN_GET_SPEC = DeviceCommandSpec(
    command_name="device sidechain get", client_method="device_sidechain_get"
)
DEVICE_SIDECHAIN_SET_SPEC = DeviceCommandSpec(
    command_name="device sidechain set", client_method="device_sidechain_set"
)
DEVICE_INSERT_SPEC = DeviceCommandSpec(command_name="device insert", client_method="device_insert")
DEVICE_DELETE_SPEC = DeviceCommandSpec(command_name="device delete", client_method="device_delete")
DEVICE_MOVE_SPEC = DeviceCommandSpec(command_name="device move", client_method="device_move")


_register_device_target_command(
    parameters_app,
    "list",
    spec=DEVICE_PARAMETERS_LIST_SPEC,
    help_text="List every parameter of any device, with display strings and choice items.",
)


@parameter_app.command("select")
def device_parameter_select(
    ctx: typer.Context,
    item: Annotated[str, typer.Argument(help="Item name from value_items")],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
    parameter_index: ParameterIndexOption = None,
    parameter_name: ParameterNameOption = None,
    parameter_query: ParameterQueryOption = None,
    parameter_key: ParameterKeyOption = None,
    parameter_ref: ParameterStableRefOption = None,
) -> None:
    """Set a choice parameter (e.g. Compressor Model) by its item name."""
    _run_device_parameter_command(
        ctx,
        spec=DEVICE_PARAMETER_SELECT_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        parameter_ref=lambda _track_ref, _device_ref: build_parameter_ref(
            parameter_index=parameter_index,
            parameter_name=parameter_name,
            parameter_query=parameter_query,
            parameter_key=parameter_key,
            parameter_ref=parameter_ref,
        ),
        extra={"item": item},
    )


@parameter_app.command("set-display")
def device_parameter_set_display(
    ctx: typer.Context,
    value: Annotated[
        float,
        typer.Argument(
            help=(
                "Bare number in the parameter's display unit, without the unit text: "
                "180 for 180 ms, 2000 for 2.00 s, -6 for -6 dB. Put negatives after --."
            )
        ),
    ],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
    parameter_index: ParameterIndexOption = None,
    parameter_name: ParameterNameOption = None,
    parameter_query: ParameterQueryOption = None,
    parameter_key: ParameterKeyOption = None,
    parameter_ref: ParameterStableRefOption = None,
) -> None:
    """Set a parameter in display units; --parameter-name alias:<name> reuses a learned alias."""
    _run_device_parameter_command(
        ctx,
        spec=DEVICE_PARAMETER_SET_DISPLAY_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        parameter_ref=lambda track_ref, device_ref: _parameter_ref(
            ctx,
            track_ref,
            device_ref,
            parameter_index=parameter_index,
            parameter_name=parameter_name,
            parameter_query=parameter_query,
            parameter_key=parameter_key,
            parameter_ref=parameter_ref,
        ),
        extra={"value": value},
    )


_register_device_target_command(
    active_app,
    "get",
    spec=DEVICE_ACTIVE_GET_SPEC,
    help_text="Read whether a device is switched on.",
)


@active_app.command("set")
def device_active_set(
    ctx: typer.Context,
    value: Annotated[bool, typer.Argument(help="Active value: true|false")],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
) -> None:
    """Switch a device on or off."""
    _run_device_target_command(
        ctx,
        spec=DEVICE_ACTIVE_SET_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        extra={"value": value},
    )


_register_device_target_command(
    preset_app,
    "list",
    spec=DEVICE_PRESET_LIST_SPEC,
    help_text="List a plug-in device's presets.",
)


@preset_app.command("set")
def device_preset_set(
    ctx: typer.Context,
    preset_index: Annotated[int, typer.Argument(help="Preset index (0-based)")],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
) -> None:
    """Select a plug-in device preset by index."""
    _run_device_target_command(
        ctx,
        spec=DEVICE_PRESET_SET_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        extra={"preset_index": preset_index},
    )


_register_device_target_command(
    sidechain_app,
    "get",
    spec=DEVICE_SIDECHAIN_GET_SPEC,
    help_text="Read a Compressor's sidechain source and the available sources.",
)


@sidechain_app.command("set")
def device_sidechain_set(
    ctx: typer.Context,
    routing_type: Annotated[
        str, typer.Option("--type", help="Sidechain source type (from 'device sidechain get')")
    ],
    routing_channel: Annotated[
        str | None,
        typer.Option("--channel", help="Sidechain source channel; omit for Live's default"),
    ] = None,
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
) -> None:
    """Route a Compressor's sidechain input from a source."""
    _run_device_target_command(
        ctx,
        spec=DEVICE_SIDECHAIN_SET_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        extra={"routing_type": routing_type, "routing_channel": routing_channel},
    )


_register_device_target_command(
    device_app,
    "delete",
    spec=DEVICE_DELETE_SPEC,
    help_text="Delete a top-level device from a track.",
)


@device_app.command("move")
def device_move(
    ctx: typer.Context,
    to_index: Annotated[int, typer.Option("--to-index", help="Final device index after the move")],
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
) -> None:
    """Move a top-level device to another position on its track."""
    _run_device_target_command(
        ctx,
        spec=DEVICE_MOVE_SPEC,
        refs=lambda: _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        ),
        extra={"to_index": to_index},
    )


@device_app.command("insert")
def device_insert(
    ctx: typer.Context,
    name: Annotated[str, typer.Argument(help="Native Live device name, e.g. Compressor")],
    index: Annotated[
        int, typer.Option("--index", help="Insertion index; -1 appends (Live 12.3+)")
    ] = -1,
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
) -> None:
    """Insert a native Live device onto a track by name (Live 12.3+)."""

    def _resolved() -> dict[str, object]:
        return {
            "track_ref": build_device_track_ref(
                track_index=track_index,
                track_name=track_name,
                selected_track=selected_track,
                track_query=track_query,
                track_ref=track_ref,
                return_track_index=return_track_index,
                return_track_name=return_track_name,
                main=main,
            ),
            "device_name": name,
            "index": index,
        }

    run_client_command_spec(
        ctx,
        spec=DEVICE_INSERT_SPEC,
        args={"track_ref": None, "device_name": name, "index": index},
        method_kwargs=_resolved,
        resolved_args=_resolved,
    )


device_app.add_typer(parameter_app, name="parameter")
device_app.add_typer(chains_app, name="chains")
device_app.add_typer(macro_app, name="macro")


def _poll_changed_parameters(
    client: object,
    track_ref: dict[str, object],
    device_ref: dict[str, object],
    *,
    duration_ms: int,
    interval_ms: int,
) -> tuple[dict[str, object], list[dict[str, object]]]:
    # shortcut: polling misses fast back-and-forth moves, upgrade to MIDI capture if it matters
    baseline = client.device_parameters_list(track_ref, device_ref)
    deadline = time.monotonic() + duration_ms / 1000.0
    changed: dict[int, dict[str, object]] = {}
    while time.monotonic() < deadline:
        time.sleep(interval_ms / 1000.0)
        current = client.device_parameters_list(track_ref, device_ref)
        changed.update(_changed_parameters(baseline, current))
    return baseline, [changed[index] for index in sorted(changed)]


def _changed_parameters(
    baseline: dict[str, object],
    current: dict[str, object],
) -> dict[int, dict[str, object]]:
    current_by_index = {int(item["index"]): item for item in current.get("parameters", [])}
    changed: dict[int, dict[str, object]] = {}
    for previous in baseline.get("parameters", []):
        index = int(previous["index"])
        latest = current_by_index.get(index)
        if latest is None:
            continue
        if abs(float(latest["value"]) - float(previous["value"])) > 1e-9:
            changed[index] = {
                "index": index,
                "name": str(latest["name"]),
                "stable_ref": latest.get("stable_ref"),
                "baseline_value": previous["value"],
                "value": latest["value"],
            }
    return changed


@device_app.command("learn")
def device_learn(
    ctx: typer.Context,
    track_index: TrackIndexOption = None,
    track_name: TrackNameOption = None,
    selected_track: SelectedTrackOption = False,
    track_query: TrackQueryOption = None,
    track_ref: TrackStableRefOption = None,
    return_track_index: ReturnTrackIndexOption = None,
    return_track_name: ReturnTrackNameOption = None,
    main: MainTrackOption = False,
    device_index: DeviceIndexOption = None,
    device_name: DeviceNameOption = None,
    selected_device: SelectedDeviceOption = False,
    device_query: DeviceQueryOption = None,
    device_ref: DeviceStableRefOption = None,
    name: Annotated[
        str | None,
        typer.Option("--name", help="Alias to save for the single changed parameter"),
    ] = None,
    duration_ms: Annotated[
        int,
        typer.Option("--duration-ms", help="How long to watch for a parameter change"),
    ] = 5000,
    interval_ms: Annotated[
        int,
        typer.Option("--interval-ms", help="Polling interval while watching"),
    ] = 200,
    force: Annotated[
        bool,
        typer.Option("--force", help="Replace an alias bound to a different parameter"),
    ] = False,
) -> None:
    def _run() -> dict[str, object]:
        command = "device learn"
        if get_runtime(ctx).read_only:
            raise read_only_violation(command)
        _validate_learn_window(duration_ms, interval_ms)
        resolved_track_ref, resolved_device_ref = _device_target_refs(
            track_index=track_index,
            track_name=track_name,
            selected_track=selected_track,
            track_query=track_query,
            track_ref=track_ref,
            return_track_index=return_track_index,
            return_track_name=return_track_name,
            main=main,
            device_index=device_index,
            device_name=device_name,
            selected_device=selected_device,
            device_query=device_query,
            device_ref=device_ref,
        )
        baseline, changed = _poll_changed_parameters(
            get_client(ctx),
            resolved_track_ref,
            resolved_device_ref,
            duration_ms=duration_ms,
            interval_ms=interval_ms,
        )
        return _learn_result(baseline, changed, name=name, force=force)

    execute_command(
        ctx,
        command="device learn",
        args={
            "track_ref": None,
            "device_ref": None,
            "name": name,
            "duration_ms": duration_ms,
            "interval_ms": interval_ms,
        },
        action=_run,
    )


def _validate_learn_window(duration_ms: int, interval_ms: int) -> None:
    if duration_ms >= 1 and 1 <= interval_ms <= duration_ms:
        return
    raise invalid_argument(
        message=(
            "duration_ms must be >= 1 and interval_ms must be in "
            f"[1, duration_ms], got {duration_ms}/{interval_ms}"
        ),
        hint="Use --duration-ms 5000 --interval-ms 200.",
    )


def _learn_result(
    baseline: dict[str, object],
    changed: list[dict[str, object]],
    *,
    name: str | None,
    force: bool,
) -> dict[str, object]:
    if name is not None and not changed:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message="no parameter changed during the learn window",
            hint="Move exactly one parameter in Live while device learn runs.",
            exit_code=ExitCode.INVALID_ARGUMENT,
            details={"changed": changed},
        )
    if name is None:
        return {
            "device_name": baseline.get("device_name"),
            "class_name": baseline.get("class_name"),
            "changed": changed,
            "alias": None,
            "profile": str(profile_path()),
        }
    if len(changed) != 1:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message=f"expected exactly one changed parameter, got {len(changed)}",
            hint="Change one parameter at a time, or rerun without --name to inspect.",
            exit_code=ExitCode.INVALID_ARGUMENT,
            details={"changed": changed},
        )
    target = changed[0]
    entry = save_alias(
        name,
        device_name=str(baseline.get("device_name", "")),
        class_name=str(baseline.get("class_name", "")),
        parameter_name=str(target["name"]),
        parameter_index=int(target["index"]),
        force=force,
    )
    return {
        "device_name": baseline.get("device_name"),
        "class_name": baseline.get("class_name"),
        "changed": changed,
        "alias": {"name": name.strip(), **entry},
        "profile": str(profile_path()),
    }


device_app.add_typer(parameters_app, name="parameters")
device_app.add_typer(active_app, name="active")
device_app.add_typer(preset_app, name="preset")
device_app.add_typer(sidechain_app, name="sidechain")


def register(app: typer.Typer) -> None:
    app.add_typer(device_app, name="device")
