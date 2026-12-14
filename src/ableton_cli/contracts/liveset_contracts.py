"""Contracts for the offline ``set`` command group."""

from __future__ import annotations

from typing import Any


def _object(properties: dict[str, Any]) -> dict[str, Any]:
    return {
        "type": "object",
        "required": list(properties),
        "properties": properties,
        "additional_properties": False,
    }


def _array(items: dict[str, Any]) -> dict[str, Any]:
    return {"type": "array", "items": items}


_STRING = {"type": "string"}
_INTEGER = {"type": "integer"}
_NULLABLE_INTEGER = {"type": ["integer", "null"]}
_NUMBER = {"type": "number"}
_BOOLEAN = {"type": "boolean"}

_PATH_ARGS = _object({"path": _STRING})
_VERSION = _object({"major": _STRING, "minor": _STRING, "creator": _STRING})
_DEVICE = _object({"class": _STRING, "name": {"type": ["string", "null"]}})
_TRACK_BASE = {
    "index": _INTEGER,
    "id": _INTEGER,
    "name": _STRING,
    "color": _INTEGER,
    "devices": _array(_DEVICE),
}

_NULLABLE_STRING = {"type": ["string", "null"]}
_NULLABLE_NUMBER = {"type": ["number", "null"]}
_NULLABLE_BOOLEAN = {"type": ["boolean", "null"]}
_SCOPE = _object({"kind": _STRING, "index": _NULLABLE_INTEGER, "name": _NULLABLE_STRING})
_PLUGIN_DEVICE = _object({"index": _INTEGER, "format": _STRING, "name": _STRING})
_FREE_SLOTS = _object({"float": _INTEGER, "enum": _INTEGER})
_CONFIGURED_PARAMETER = _object(
    {
        "id": _INTEGER,
        "name": _STRING,
        "kind": _STRING,
        "visual_index": _INTEGER,
        "target": _STRING,
    }
)
_SCANNED_PARAMETER = {
    "id": _INTEGER,
    "name": _STRING,
    "item_count": _NULLABLE_INTEGER,
    "value": _NULLABLE_NUMBER,
}
_TRACK_SELECTOR_ARGS = {
    "track_index": _NULLABLE_INTEGER,
    "track_name": _NULLABLE_STRING,
    "return_track_index": _NULLABLE_INTEGER,
    "main": _BOOLEAN,
}

LIVESET_CONTRACTS: dict[str, dict[str, dict[str, Any]]] = {
    "set automation write": {
        "args": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "target": _STRING,
                "track_index": _NULLABLE_INTEGER,
                "track_name": _NULLABLE_STRING,
                "return_track_index": _NULLABLE_INTEGER,
                "main": _BOOLEAN,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "scope": _object(
                    {"kind": _STRING, "index": _NULLABLE_INTEGER, "name": _NULLABLE_STRING}
                ),
                "target": _STRING,
                "parameter": _STRING,
                "point_count": _INTEGER,
                "replaced_point_count": _INTEGER,
            }
        ),
    },
    "set clip replace-audio": {
        "args": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "audio_path": _STRING,
                "track_index": _NULLABLE_INTEGER,
                "track_name": _NULLABLE_STRING,
                "scene": _NULLABLE_INTEGER,
                "start": _NULLABLE_NUMBER,
                "clamp_markers": _BOOLEAN,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "scope": _object(
                    {"kind": _STRING, "index": _NULLABLE_INTEGER, "name": _NULLABLE_STRING}
                ),
                "scene": _NULLABLE_INTEGER,
                "start": _NULLABLE_NUMBER,
                "clip": _STRING,
                "previous_path": _STRING,
                "audio_path": _STRING,
                "relative_path": _STRING,
                "relative_path_type": _INTEGER,
            }
        ),
    },
    "set follow-action": {
        "args": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "track_index": _NULLABLE_INTEGER,
                "track_name": _NULLABLE_STRING,
                "scene": _NULLABLE_INTEGER,
                "start": _NULLABLE_NUMBER,
                "action_a": _NULLABLE_STRING,
                "action_b": _NULLABLE_STRING,
                "chance_a": _NULLABLE_NUMBER,
                "chance_b": _NULLABLE_NUMBER,
                "time": _NULLABLE_NUMBER,
                "linked": _NULLABLE_BOOLEAN,
                "enabled": _NULLABLE_BOOLEAN,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "scope": _object(
                    {"kind": _STRING, "index": _NULLABLE_INTEGER, "name": _NULLABLE_STRING}
                ),
                "scene": _NULLABLE_INTEGER,
                "start": _NULLABLE_NUMBER,
                "clip": _STRING,
                "updated": _array(_STRING),
            }
        ),
    },
    "set inspect": {
        "args": _PATH_ARGS,
        "result": _object(
            {
                "path": _STRING,
                "version": _VERSION,
                "song": _object(
                    {
                        "tempo": _NUMBER,
                        "tempo_automated": _BOOLEAN,
                        "time_signature": _object({"numerator": _INTEGER, "denominator": _INTEGER}),
                        "scale": _object(
                            {"root_note": _INTEGER, "name_index": _INTEGER, "in_key": _BOOLEAN}
                        ),
                    }
                ),
                "tracks": _array(
                    _object(
                        {
                            **_TRACK_BASE,
                            "type": _STRING,
                            "group_id": _NULLABLE_INTEGER,
                            "session_clip_count": _INTEGER,
                            "arrangement_clip_count": _INTEGER,
                        }
                    )
                ),
                "return_tracks": _array(_object(_TRACK_BASE)),
                "scenes": _array(_object({"index": _INTEGER, "name": _STRING})),
                "locators": _array(_object({"id": _INTEGER, "time": _NUMBER, "name": _STRING})),
                "plugins": _array(_object({"format": _STRING, "name": _STRING, "count": _INTEGER})),
            }
        ),
    },
    "set lint": {
        "args": _PATH_ARGS,
        "result": _object(
            {
                "path": _STRING,
                "version": _VERSION,
                "error_count": _INTEGER,
                "warning_count": _INTEGER,
                "findings": _array(
                    _object(
                        {
                            "severity": _STRING,
                            "code": _STRING,
                            "message": _STRING,
                            "details": {"type": "object"},
                        }
                    )
                ),
                "media": _object(
                    {
                        "checked_count": _INTEGER,
                        "unchecked_count": _INTEGER,
                        "unchecked_by_relative_path_type": {"type": "object"},
                    }
                ),
            }
        ),
    },
    "set diff": {
        "args": _object({"from": _STRING, "to": _STRING}),
        "result": _object(
            {
                "from_path": _STRING,
                "to_path": _STRING,
                "added": {"type": "object"},
                "removed": {"type": "object"},
                "changed": {"type": "object"},
            }
        ),
    },
    "set plugins params": {
        "args": _object(
            {
                "path": _STRING,
                "device_index": _INTEGER,
                **_TRACK_SELECTOR_ARGS,
                "available": _BOOLEAN,
                "db": _NULLABLE_STRING,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "scope": _SCOPE,
                "device": _PLUGIN_DEVICE,
                "free_slots": _FREE_SLOTS,
                "configured": _array(_CONFIGURED_PARAMETER),
                "available": {
                    "type": ["array", "null"],
                    "items": _object({**_SCANNED_PARAMETER, "configured": _BOOLEAN}),
                },
            }
        ),
    },
    "set plugins configure": {
        "args": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "device_index": _INTEGER,
                "parameter": _array(_STRING),
                **_TRACK_SELECTOR_ARGS,
                "db": _NULLABLE_STRING,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "scope": _SCOPE,
                "device": _PLUGIN_DEVICE,
                "added": _array(_CONFIGURED_PARAMETER),
                "already_configured": _array(_object(_SCANNED_PARAMETER)),
                "free_slots": _FREE_SLOTS,
            }
        ),
    },
    "set plugins preset": {
        "args": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "device_index": _INTEGER,
                "preset": _STRING,
                **_TRACK_SELECTOR_ARGS,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "scope": _SCOPE,
                "device": _PLUGIN_DEVICE,
                "preset": _STRING,
                "updated_parameters": _INTEGER,
            }
        ),
    },
    "set modulator map": {
        "args": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "device_index": _INTEGER,
                "slot": _INTEGER,
                "target": _STRING,
                **_TRACK_SELECTOR_ARGS,
                "target_track_index": _NULLABLE_INTEGER,
                "target_track_name": _NULLABLE_STRING,
                "target_return_track_index": _NULLABLE_INTEGER,
                "target_main": _BOOLEAN,
            }
        ),
        "result": _object(
            {
                "path": _STRING,
                "out": _STRING,
                "scope": _SCOPE,
                "device_index": _INTEGER,
                "slot": _INTEGER,
                "target_scope": _SCOPE,
                "target": _STRING,
                "parameter": _STRING,
                "replaced": _BOOLEAN,
            }
        ),
    },
}
