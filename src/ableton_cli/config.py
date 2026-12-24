from __future__ import annotations

import json
import logging
import os
import shutil
import tomllib
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from platformdirs import user_config_dir

from .errors import AppError, ErrorCode, ExitCode

ENV_PREFIX = "ABLETON_CLI_"


@dataclass(slots=True)
class Settings:
    host: str = "127.0.0.1"
    port: int = 8765
    timeout_ms: int = 15000
    log_level: str = "INFO"
    log_file: str | None = None
    protocol_version: int = 3
    config_path: str | None = None
    auth_token: str | None = None

    def to_public_dict(self) -> dict[str, Any]:
        data = asdict(self)
        data["auth_token"] = "***" if self.auth_token is not None else None
        return data


DEFAULT_SETTINGS = Settings()
CONFIG_SET_KEYS = frozenset({"host", "port", "timeout_ms", "protocol_version", "auth_token"})


def default_config_path() -> Path:
    return Path(user_config_dir("ableton-cli", "ableton-cli")) / "config.toml"


def parse_env() -> dict[str, Any]:
    # An empty auth_token or log_level is what "VAR= command" leaves behind; it means unset.
    return {
        "host": os.getenv(f"{ENV_PREFIX}HOST"),
        "port": os.getenv(f"{ENV_PREFIX}PORT"),
        "timeout_ms": os.getenv(f"{ENV_PREFIX}TIMEOUT_MS"),
        "log_level": os.getenv(f"{ENV_PREFIX}LOG_LEVEL") or None,
        "log_file": os.getenv(f"{ENV_PREFIX}LOG_FILE"),
        "protocol_version": os.getenv(f"{ENV_PREFIX}PROTOCOL_VERSION"),
        "auth_token": os.getenv(f"{ENV_PREFIX}AUTH_TOKEN") or None,
    }


def _normalize_int(name: str, value: Any) -> int:
    try:
        if isinstance(value, bool):
            raise TypeError("a boolean is not an integer")
        return int(value)
    except (TypeError, ValueError) as exc:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Invalid integer for '{name}': {value}",
            hint="Fix the config value or pass a valid CLI option.",
            exit_code=ExitCode.CONFIG_INVALID,
        ) from exc


def _normalize_str(name: str, value: Any) -> str:
    if not isinstance(value, str):
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Invalid string for '{name}': {value}",
            hint="Fix the config value or pass a valid CLI option.",
            exit_code=ExitCode.CONFIG_INVALID,
        )
    return value


def _load_file_values(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {}

    try:
        raw = tomllib.loads(path.read_text(encoding="utf-8"))
    except (tomllib.TOMLDecodeError, UnicodeDecodeError, OSError) as exc:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Failed to read config file: {path}",
            hint="Check the TOML syntax, UTF-8 encoding and file permissions.",
            exit_code=ExitCode.CONFIG_INVALID,
        ) from exc

    if not isinstance(raw, dict):
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Config file root must be a table: {path}",
            hint="Use key/value pairs at the top level.",
            exit_code=ExitCode.CONFIG_INVALID,
        )

    return raw


def _settings_from_merged(merged: dict[str, Any], *, resolved_path: Path) -> Settings:
    host = _normalize_str("host", merged["host"]) if "host" in merged else DEFAULT_SETTINGS.host
    port = _normalize_int("port", merged["port"]) if "port" in merged else DEFAULT_SETTINGS.port
    timeout_ms = (
        _normalize_int("timeout_ms", merged["timeout_ms"])
        if "timeout_ms" in merged
        else DEFAULT_SETTINGS.timeout_ms
    )
    log_level = (
        _normalize_str("log_level", merged["log_level"])
        if "log_level" in merged
        else DEFAULT_SETTINGS.log_level
    )
    log_file = (
        _normalize_str("log_file", merged["log_file"])
        if "log_file" in merged and merged["log_file"] is not None
        else None
    )
    protocol_version = (
        _normalize_int("protocol_version", merged["protocol_version"])
        if "protocol_version" in merged
        else DEFAULT_SETTINGS.protocol_version
    )
    auth_token = (
        _normalize_str("auth_token", merged["auth_token"])
        if "auth_token" in merged and merged["auth_token"] is not None
        else None
    )

    if auth_token is not None and not auth_token.strip():
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message="auth_token must not be empty",
            hint=(
                f"Set or remove auth_token in {resolved_path}, or fix --auth-token or "
                f"{ENV_PREFIX}AUTH_TOKEN if you use them."
            ),
            exit_code=ExitCode.CONFIG_INVALID,
        )
    if log_level.strip().upper() not in logging.getLevelNamesMapping():
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Invalid log_level: {log_level!r}",
            hint=(
                f"Use DEBUG, INFO, WARNING, ERROR or CRITICAL for log_level in {resolved_path} "
                f"or {ENV_PREFIX}LOG_LEVEL."
            ),
            exit_code=ExitCode.CONFIG_INVALID,
        )
    if not host:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message="host must not be empty",
            hint="Set host to a reachable IP or hostname.",
            exit_code=ExitCode.CONFIG_INVALID,
        )
    if not (1 <= port <= 65535):
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"port out of range: {port}",
            hint="Use a port between 1 and 65535.",
            exit_code=ExitCode.CONFIG_INVALID,
        )
    if timeout_ms <= 0:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"timeout_ms must be positive: {timeout_ms}",
            hint="Use a positive timeout in milliseconds.",
            exit_code=ExitCode.CONFIG_INVALID,
        )
    if protocol_version <= 0:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"protocol_version must be positive: {protocol_version}",
            hint="Set protocol_version to 3.",
            exit_code=ExitCode.CONFIG_INVALID,
        )

    return Settings(
        host=host,
        port=port,
        timeout_ms=timeout_ms,
        log_level=log_level,
        log_file=log_file,
        protocol_version=protocol_version,
        config_path=str(resolved_path),
        auth_token=auth_token,
    )


def _serialize_toml_value(value: Any) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return str(value)
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False)
    raise AppError(
        error_code=ErrorCode.CONFIG_INVALID,
        message=f"Unsupported value type for config serialization: {type(value).__name__}",
        hint="Use scalar TOML values for config entries.",
        exit_code=ExitCode.CONFIG_INVALID,
    )


def _render_config_content(values: dict[str, Any]) -> str:
    ordered_keys = [
        "host",
        "port",
        "timeout_ms",
        "log_level",
        "log_file",
        "protocol_version",
        "auth_token",
    ]
    lines: list[str] = []

    for key in ordered_keys:
        if key not in values:
            continue
        value = values[key]
        if value is None:
            continue
        lines.append(f"{key} = {_serialize_toml_value(value)}")

    for key in sorted(values):
        if key in ordered_keys:
            continue
        value = values[key]
        if value is None:
            continue
        lines.append(f"{key} = {_serialize_toml_value(value)}")

    lines.append("")
    return "\n".join(lines)


def resolve_settings(
    cli_overrides: dict[str, Any] | None = None,
    config_path: Path | None = None,
) -> Settings:
    cli_overrides = cli_overrides or {}
    resolved_path = config_path or default_config_path()

    file_values = _load_file_values(resolved_path)
    env_values = parse_env()

    merged: dict[str, Any] = {}
    merged.update(file_values)
    merged.update({k: v for k, v in env_values.items() if v is not None})
    merged.update({k: v for k, v in cli_overrides.items() if v is not None})
    return _settings_from_merged(merged, resolved_path=resolved_path)


def render_default_config() -> str:
    return "\n".join(
        [
            'host = "127.0.0.1"',
            "port = 8765",
            "timeout_ms = 15000",
            'log_level = "INFO"',
            f"protocol_version = {DEFAULT_SETTINGS.protocol_version}",
            "",
        ]
    )


def _write_config_file(path: Path, content: str, *, private: bool) -> None:
    """Replace the file in one step; ``private`` makes it readable by its owner only."""
    # Resolved so a symlinked config keeps its link.
    target = path.resolve()
    temporary = target.with_name(f".{target.name}.{os.getpid()}.tmp")
    try:
        target.parent.mkdir(parents=True, exist_ok=True)
        try:
            # The mode is set while the file is still empty, so the token is never exposed.
            temporary.touch(mode=0o600 if private else 0o666)
            if private:
                os.chmod(temporary, 0o600)
            elif target.exists():
                shutil.copymode(target, temporary)
            temporary.write_text(content, encoding="utf-8")
            os.replace(temporary, target)
        except BaseException:
            temporary.unlink(missing_ok=True)
            raise
    except OSError as exc:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Failed to write config file: {path}",
            hint="Check that the config directory exists and is writable.",
            exit_code=ExitCode.CONFIG_INVALID,
        ) from exc


def init_config_file(path: Path, dry_run: bool = False) -> dict[str, Any]:
    content = render_default_config()
    existed = path.exists()
    if existed and not dry_run:
        # Rewriting would drop the user's port and auth_token.
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message=f"Config file already exists: {path}",
            hint="Change values with 'ableton-cli config set', or delete the file first.",
            exit_code=ExitCode.INVALID_ARGUMENT,
        )
    if not dry_run:
        _write_config_file(path, content, private=False)

    return {
        "path": str(path),
        "existed": existed,
        "written": not dry_run,
        "dry_run": dry_run,
    }


def update_config_value(path: Path, *, key: str, value: Any) -> dict[str, Any]:
    if key not in CONFIG_SET_KEYS:
        allowed = ", ".join(sorted(CONFIG_SET_KEYS))
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"Unsupported config key for updates: {key}",
            hint=f"Use one of: {allowed}",
            exit_code=ExitCode.CONFIG_INVALID,
        )

    existing = _load_file_values(path)
    merged = dict(existing)
    merged[key] = value
    settings = _settings_from_merged(merged, resolved_path=path)

    _write_config_file(
        path, _render_config_content(merged), private=settings.auth_token is not None
    )

    return {
        "path": str(path),
        "key": key,
        "value": settings.to_public_dict()[key],
        "settings": settings.to_public_dict(),
    }


_HEADLESS_TRUE = frozenset({"1", "true", "yes", "on"})
_HEADLESS_FALSE = frozenset({"0", "false", "no", "off"})


def parse_headless_env() -> bool:
    raw = os.getenv(f"{ENV_PREFIX}HEADLESS")
    if raw is None:
        return False
    normalized = raw.strip().lower()
    if not normalized or normalized in _HEADLESS_FALSE:
        return False
    if normalized in _HEADLESS_TRUE:
        return True
    raise AppError(
        error_code=ErrorCode.CONFIG_INVALID,
        message=f"Invalid boolean for 'ABLETON_CLI_HEADLESS': {raw}",
        hint="Use true/false or 1/0.",
        exit_code=ExitCode.CONFIG_INVALID,
    )
