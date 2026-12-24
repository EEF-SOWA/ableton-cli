from __future__ import annotations

import time
from pathlib import Path
from typing import Annotated

import typer

from ..completion import completion_help
from ..config import default_config_path, init_config_file, update_config_value
from ..doctor import run_doctor
from ..errors import AppError, ErrorCode, ExitCode
from ..installer import PluginSkill, install_remote_script, install_skill
from ..live_dialog import click_recover, wait_and_recover
from ..live_restart import DEFAULT_APP, restart_live
from ..live_set import hide_best_effort
from ..plugins.environment import PluginEnvironment
from ..plugins.manifest import plugin_manifest_path
from ..plugins.status import plugin_health
from ..runtime import (
    RuntimeContext,
    execute_command,
    get_client,
    get_runtime,
    require_writable,
)
from ._validation import invalid_argument, require_non_empty_string

config_app = typer.Typer(help="Configuration commands", no_args_is_help=True)

_PLAIN_CONFIG_KEYS = frozenset({"host", "port", "timeout_ms", "protocol_version", "log_level"})
RECOVER_WAIT_SECONDS = 45.0
RECOVER_FOLLOW_UP_SECONDS = 15.0


def _format_doctor_human(result: dict[str, object]) -> str:
    summary = result.get("summary", {})
    checks = result.get("checks", [])

    lines = [
        "Doctor Results",
        (
            f"PASS={summary.get('pass', 0)} "
            f"WARN={summary.get('warn', 0)} "
            f"FAIL={summary.get('fail', 0)}"
        ),
    ]

    if isinstance(checks, list):
        for check in checks:
            if not isinstance(check, dict):
                continue
            status = check.get("status", "UNKNOWN")
            name = check.get("name", "unknown")
            hint = check.get("hint")
            lines.append(f"[{status}] {name}")
            if hint:
                lines.append(f"hint: {hint}")

    return "\n".join(lines)


@config_app.command("init")
def config_init(
    ctx: typer.Context,
    dry_run: Annotated[
        bool,
        typer.Option(
            "--dry-run",
            help="Print what would be written without creating/updating the config file.",
        ),
    ] = False,
) -> None:
    runtime = get_runtime(ctx)
    config_path = Path(runtime.settings.config_path or default_config_path())

    def _run() -> dict[str, object]:
        if not dry_run:
            require_writable(ctx, "config init")
        return init_config_file(path=config_path, dry_run=dry_run)

    execute_command(
        ctx,
        command="config init",
        args={"path": str(config_path), "dry_run": dry_run},
        action=_run,
    )


@config_app.command("show")
def config_show(ctx: typer.Context) -> None:
    runtime = get_runtime(ctx)

    execute_command(
        ctx,
        command="config show",
        args={},
        action=lambda: runtime.settings.to_public_dict(),
    )


@config_app.command("set")
def config_set(
    ctx: typer.Context,
    key: Annotated[
        str, typer.Argument(help="Config key: host|port|timeout_ms|protocol_version|auth_token")
    ],
    value: Annotated[str, typer.Argument(help="Value to set")],
) -> None:
    def _parse_value(raw_key: str, raw_value: str) -> tuple[str, object]:
        normalized_key = raw_key.strip().lower().replace("-", "_")
        parsed_value = require_non_empty_string(
            "value",
            raw_value,
            hint="Pass a non-empty value.",
        )

        if normalized_key in {"host", "auth_token"}:
            return normalized_key, parsed_value
        if normalized_key in {"port", "timeout_ms", "protocol_version"}:
            try:
                return normalized_key, int(parsed_value)
            except ValueError as exc:
                raise invalid_argument(
                    message=f"value for {normalized_key} must be an integer, got {raw_value!r}",
                    hint=f"Pass an integer value for '{normalized_key}'.",
                ) from exc
        raise invalid_argument(
            message=f"unsupported config key: {raw_key}",
            hint="Use one of: host, port, timeout_ms, protocol_version, auth_token.",
        )

    def _run() -> dict[str, object]:
        require_writable(ctx, "config set")
        runtime = get_runtime(ctx)
        config_path = Path(runtime.settings.config_path or default_config_path())
        normalized_key, parsed_value = _parse_value(key, value)
        return update_config_value(config_path, key=normalized_key, value=parsed_value)

    # An unknown key may be a misspelled auth_token, so only known plain keys show their value.
    shown = key.strip().lower().replace("-", "_") in _PLAIN_CONFIG_KEYS
    execute_command(
        ctx,
        command="config set",
        args={"key": key, "value": value if shown else "***"},
        action=_run,
    )


def _run_doctor(runtime: RuntimeContext) -> dict[str, object]:
    return run_doctor(
        runtime.settings,
        platform_paths=runtime.platform_paths,
        plugin_health=plugin_health(
            runtime.plugins,
            manifest_path=plugin_manifest_path(),
            environment=PluginEnvironment(),
        ),
    )


def _register_doctor_command(app: typer.Typer) -> None:
    @app.command("doctor")
    def doctor(ctx: typer.Context) -> None:
        def _run() -> dict[str, object]:
            return _run_doctor(get_runtime(ctx))

        execute_command(
            ctx,
            command="doctor",
            args={},
            action=_run,
            human_formatter=_format_doctor_human,
        )


def _register_install_remote_script_command(app: typer.Typer) -> None:
    @app.command("install-remote-script")
    def install_remote_script_command(
        ctx: typer.Context,
        yes: Annotated[
            bool,
            typer.Option(
                "--yes",
                "-y",
                help="Confirm installation in non-interactive runs.",
            ),
        ] = False,
        dry_run: Annotated[
            bool,
            typer.Option(
                "--dry-run",
                help="Print the installation plan without modifying files.",
            ),
        ] = False,
        verify: Annotated[
            bool,
            typer.Option(
                "--verify",
                help="Run doctor after installation and include capability checks.",
            ),
        ] = False,
        restart_live_flag: Annotated[
            bool,
            typer.Option(
                "--restart-live",
                help=(
                    "Quit Ableton Live after installing, force-kill it if it ignores the quit for "
                    "the grace period, then relaunch it. Requires --yes."
                ),
            ),
        ] = False,
        no_recover: Annotated[
            bool,
            typer.Option(
                "--no-recover",
                help=(
                    "With --restart-live: decline Live's crash-recovery dialog and open a clean "
                    "set instead, discarding the unsaved work it would have recovered."
                ),
            ),
        ] = False,
        grace_seconds: Annotated[
            float,
            typer.Option(
                "--restart-grace-seconds",
                help="Seconds to wait after the quit request before force-killing Live.",
            ),
        ] = 10.0,
        app: Annotated[
            str,
            typer.Option("--live-app", help="Ableton Live application name for the restart."),
        ] = DEFAULT_APP,
    ) -> None:
        def _run() -> dict[str, object]:
            runtime = get_runtime(ctx)
            if not dry_run:
                require_writable(ctx, "install-remote-script")
            if no_recover and not restart_live_flag:
                raise invalid_argument(
                    message="--no-recover only applies with --restart-live.",
                    hint="Add --restart-live, or drop --no-recover.",
                )
            if restart_live_flag and not yes:
                raise invalid_argument(
                    message="--restart-live quits Live and requires --yes.",
                    hint="Add --yes to confirm the Live restart.",
                )
            install_result = install_remote_script(
                yes=yes,
                dry_run=dry_run,
                platform_paths=runtime.platform_paths,
            )
            restart_result: dict[str, object] | None = None
            if restart_live_flag and not dry_run:
                restart_kwargs: dict[str, object] = {
                    "app": app,
                    "grace_seconds": grace_seconds,
                    "recover_dialog": lambda: wait_and_recover(
                        RECOVER_WAIT_SECONDS,
                        click=lambda: click_recover(recover=not no_recover, dismiss_ok=True),
                        follow_up=RECOVER_FOLLOW_UP_SECONDS,
                    ),
                }
                if runtime.headless:
                    restart_kwargs["headless"] = True
                restart_result = restart_live(**restart_kwargs)  # type: ignore[arg-type]
                if runtime.headless:
                    hide_best_effort()
            if not verify:
                return (
                    {**install_result, "restart": restart_result}
                    if restart_result
                    else install_result
                )
            doctor_result = _run_doctor(runtime)
            return {
                **install_result,
                **({"restart": restart_result} if restart_result else {}),
                "verification": doctor_result,
            }

        execute_command(
            ctx,
            command="install-remote-script",
            args={
                "yes": yes,
                "dry_run": dry_run,
                "verify": verify,
                "restart_live": restart_live_flag,
                "grace_seconds": grace_seconds,
                "app": app,
            },
            action=_run,
        )


def _register_install_skill_command(app: typer.Typer) -> None:
    @app.command("install-skill")
    def install_skill_command(
        ctx: typer.Context,
        yes: Annotated[
            bool,
            typer.Option(
                "--yes",
                "-y",
                help="Confirm installation in non-interactive runs.",
            ),
        ] = False,
        dry_run: Annotated[
            bool,
            typer.Option(
                "--dry-run",
                help="Print the installation plan without modifying files.",
            ),
        ] = False,
        target: Annotated[
            str,
            typer.Option(
                "--target",
                help="Skill installation target (codex, claude, or cursor).",
                case_sensitive=False,
            ),
        ] = "codex",
    ) -> None:
        normalized_target = target.strip().lower()

        def _run() -> dict[str, object]:
            runtime = get_runtime(ctx)
            if not dry_run:
                require_writable(ctx, "install-skill")
            return install_skill(
                yes=yes,
                dry_run=dry_run,
                platform_paths=runtime.platform_paths,
                target=normalized_target,
                plugin_skills=[
                    PluginSkill(plugin=loaded.name, path=path)
                    for loaded in runtime.plugins.loaded
                    for path in loaded.plugin.skills
                ],
            )

        execute_command(
            ctx,
            command="install-skill",
            args={"yes": yes, "dry_run": dry_run, "target": normalized_target},
            action=_run,
        )


def _register_ping_command(app: typer.Typer) -> None:
    @app.command("ping")
    def ping(ctx: typer.Context) -> None:
        def _run() -> dict[str, object]:
            start = time.perf_counter()
            result = get_client(ctx).ping()
            rtt_ms = (time.perf_counter() - start) * 1000
            runtime = get_runtime(ctx)
            return {
                "host": runtime.settings.host,
                "port": runtime.settings.port,
                "protocol_version": result.get("protocol_version"),
                "remote_script_version": result.get("remote_script_version"),
                "supported_commands": result.get("supported_commands"),
                "command_set_hash": result.get("command_set_hash"),
                "api_support": result.get("api_support"),
                "rtt_ms": round(rtt_ms, 3),
            }

        execute_command(
            ctx,
            command="ping",
            args={},
            action=_run,
        )


def _register_wait_ready_command(app: typer.Typer) -> None:
    @app.command("wait-ready")
    def wait_ready(
        ctx: typer.Context,
        max_wait_ms: Annotated[
            int,
            typer.Option("--max-wait-ms", help="Maximum wait duration in milliseconds"),
        ] = 60000,
        interval_ms: Annotated[
            int,
            typer.Option("--interval-ms", help="Polling interval in milliseconds"),
        ] = 250,
    ) -> None:
        def _run() -> dict[str, object]:
            if max_wait_ms <= 0:
                raise AppError(
                    error_code=ErrorCode.INVALID_ARGUMENT,
                    message=f"max_wait_ms must be > 0, got {max_wait_ms}",
                    hint="Use a positive --max-wait-ms value.",
                    exit_code=ExitCode.INVALID_ARGUMENT,
                )
            if interval_ms <= 0:
                raise AppError(
                    error_code=ErrorCode.INVALID_ARGUMENT,
                    message=f"interval_ms must be > 0, got {interval_ms}",
                    hint="Use a positive --interval-ms value.",
                    exit_code=ExitCode.INVALID_ARGUMENT,
                )

            started_at = time.perf_counter()
            attempts = 0
            last_error: AppError | None = None
            while True:
                attempts += 1
                try:
                    ping_result = get_client(ctx).ping()
                    elapsed_ms = (time.perf_counter() - started_at) * 1000.0
                    return {
                        "ready": True,
                        "attempts": attempts,
                        "elapsed_ms": round(elapsed_ms, 3),
                        "protocol_version": ping_result.get("protocol_version"),
                        "remote_script_version": ping_result.get("remote_script_version"),
                    }
                except AppError as exc:
                    last_error = exc
                    elapsed_ms = (time.perf_counter() - started_at) * 1000.0
                    if elapsed_ms >= float(max_wait_ms):
                        timeout_message = (
                            "Timed out waiting for Ableton readiness after "
                            f"{round(elapsed_ms, 3)}ms"
                        )
                        raise AppError(
                            error_code=ErrorCode.TIMEOUT,
                            message=timeout_message,
                            hint=exc.hint
                            or "Start Ableton Live and enable the Remote Script, then retry.",
                            exit_code=ExitCode.TIMEOUT,
                            details={
                                "attempts": attempts,
                                "elapsed_ms": round(elapsed_ms, 3),
                                "last_error": last_error.to_payload() if last_error else None,
                            },
                        ) from exc
                    time.sleep(interval_ms / 1000.0)

        execute_command(
            ctx,
            command="wait-ready",
            args={"max_wait_ms": max_wait_ms, "interval_ms": interval_ms},
            action=_run,
        )


def _register_completion_command(app: typer.Typer) -> None:
    @app.command("completion")
    def completion(ctx: typer.Context) -> None:
        execute_command(
            ctx,
            command="completion",
            args={},
            action=lambda: {"message": completion_help()},
        )


def register(app: typer.Typer) -> None:
    app.add_typer(config_app, name="config")
    _register_doctor_command(app)
    _register_install_remote_script_command(app)
    _register_install_skill_command(app)
    _register_ping_command(app)
    _register_wait_ready_command(app)
    _register_completion_command(app)
