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
    payload = _read_profile_payload(path)
    aliases: dict[str, dict[str, Any]] = {}
    for raw_name, entry in (payload.get("aliases") or {}).items():
        aliases[str(raw_name)] = _validated_alias_entry(raw_name, entry, path)
    return aliases


def _read_profile_payload(path: Path) -> dict[str, Any]:
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise DeviceProfileError(f"device profile {path} is not valid JSON") from exc
    if not isinstance(payload, dict) or not isinstance(payload.get("aliases", {}), dict):
        raise DeviceProfileError(f"device profile {path} has no aliases object")
    return payload


def _validated_alias_entry(raw_name: str, entry: Any, path: Path) -> dict[str, Any]:
    if not isinstance(entry, dict):
        raise DeviceProfileError(f"alias {raw_name!r} in {path} is not an object")
    required_strings = ("device_name", "class_name", "parameter_name")
    if any(not isinstance(entry.get(key), str) or not entry.get(key) for key in required_strings):
        raise DeviceProfileError(f"alias {raw_name!r} in {path} is incomplete")
    if not isinstance(entry.get("parameter_index"), int):
        raise DeviceProfileError(f"alias {raw_name!r} in {path} is incomplete")
    return dict(entry)


def save_alias(
    alias: str,
    *,
    device_name: str,
    class_name: str,
    parameter_name: str,
    parameter_index: int,
    force: bool = False,
) -> dict[str, Any]:
    name = alias.strip()
    if not name:
        raise DeviceProfileError("alias must not be empty")
    aliases = load_aliases()
    existing = aliases.get(name)
    if existing is not None and not force:
        same_target = (
            existing["device_name"] == device_name
            and existing["class_name"] == class_name
            and existing["parameter_name"] == parameter_name
        )
        if not same_target:
            raise DeviceProfileError(
                f"alias {name!r} is already bound to {existing['device_name']!r} "
                f"/ {existing['parameter_name']!r}; pass --force to replace it"
            )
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
    temp = path.with_name(path.name + ".tmp")
    temp.write_text(payload + "\n", encoding="utf-8")
    temp.replace(path)
    return entry


def resolve_alias(alias: str) -> dict[str, Any]:
    aliases = load_aliases()
    if alias not in aliases:
        raise DeviceProfileError(
            f"unknown alias {alias!r}; run 'device learn --name {alias}' first"
        )
    return dict(aliases[alias])
