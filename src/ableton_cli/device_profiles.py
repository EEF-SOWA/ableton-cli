"""Named device-parameter aliases learned from Live.

Profiles live in one JSON file. device learn records the parameter that
changed during its window under a friendly name, and the parameter commands
accept that name through --parameter-alias.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

import platformdirs

_ENV_OVERRIDE = "ABLETON_CLI_DEVICE_PROFILES"


class DeviceProfileError(ValueError):
    """Raised when the alias file cannot be read or an alias is unknown."""


def profile_path() -> Path:
    override = os.environ.get(_ENV_OVERRIDE)
    if override:
        return Path(override)
    return Path(platformdirs.user_config_dir("ableton-cli")) / "device_profiles.json"


def load_aliases() -> dict[str, dict[str, Any]]:
    path = profile_path()
    if not path.exists():
        return {}
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise DeviceProfileError(f"device profile {path} is not valid JSON") from exc
    if not isinstance(payload, dict) or not isinstance(payload.get("aliases", {}), dict):
        raise DeviceProfileError(f"device profile {path} has no aliases object")
    return {str(name): dict(entry) for name, entry in (payload.get("aliases") or {}).items()}


def save_alias(
    alias: str,
    *,
    device_name: str,
    class_name: str,
    parameter_name: str,
    parameter_index: int,
) -> dict[str, Any]:
    name = alias.strip()
    if not name:
        raise DeviceProfileError("alias must not be empty")
    aliases = load_aliases()
    entry = {
        "device_name": device_name,
        "class_name": class_name,
        "parameter_name": parameter_name,
        "parameter_index": parameter_index,
    }
    aliases[name] = entry
    path = profile_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps({"aliases": aliases}, indent=2, sort_keys=True)
    path.write_text(payload + "\n", encoding="utf-8")
    return entry


def resolve_alias(alias: str) -> dict[str, Any]:
    aliases = load_aliases()
    if alias not in aliases:
        raise DeviceProfileError(
            f"unknown alias {alias!r}; run 'device learn --name {alias}' first"
        )
    return dict(aliases[alias])
