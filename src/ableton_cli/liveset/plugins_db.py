"""Read-only inspection of Ableton Live's scanned plugin SQLite database."""

from __future__ import annotations

import sqlite3
from pathlib import Path
from typing import Any
from urllib.parse import quote

from ..errors import AppError, ErrorCode, ExitCode

_ALLOWED_FORMATS = frozenset({"all", "vst2", "vst3", "au"})


def _default_db_candidates() -> list[Path]:
    base = Path.home() / "Library" / "Application Support" / "Ableton" / "Live Database"
    if not base.is_dir():
        return []
    return sorted(base.glob("Live-plugins-*.db"))


def resolve_plugin_db_path(db_path: Path | None) -> Path:
    """Return the explicit plugin DB path or the newest Live-plugins-*.db on macOS."""
    if db_path is not None:
        if not db_path.is_file():
            raise AppError(
                error_code=ErrorCode.INVALID_ARGUMENT,
                message=f"Plugin database not found: {db_path}",
                hint="Pass a valid Live-plugins-*.db path via --db.",
                exit_code=ExitCode.INVALID_ARGUMENT,
            )
        return db_path
    candidates = _default_db_candidates()
    if not candidates:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message="Could not locate Live-plugins-*.db in Ableton Live Database directory",
            hint="Open Ableton Live once to scan plug-ins, or pass --db <path>.",
            exit_code=ExitCode.INVALID_ARGUMENT,
        )
    return candidates[-1]


def _plugin_format(dev_identifier: str) -> str:
    lowered = dev_identifier.lower()
    if lowered.startswith("device:vst3:"):
        return "vst3"
    if lowered.startswith("device:vst:"):
        return "vst2"
    if lowered.startswith("device:au:") or lowered.startswith("device:audiounit:"):
        return "au"
    return "other"


def list_scanned_plugins(
    db_path: Path | None = None,
    *,
    fmt: str = "all",
    query: str | None = None,
    include_disabled: bool = False,
) -> dict[str, Any]:
    """Query scanned plug-ins from Live-plugins-*.db in read-only mode."""
    normalized_fmt = fmt.strip().lower()
    if normalized_fmt not in _ALLOWED_FORMATS:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message=f"Unsupported plug-in format {fmt!r}",
            hint="Use one of: all, vst2, vst3, au.",
            exit_code=ExitCode.INVALID_ARGUMENT,
        )

    resolved = resolve_plugin_db_path(db_path)
    needle = query.strip().lower() if query else None

    conn = sqlite3.connect(f"file:{quote(str(resolved))}?mode=ro", uri=True)
    try:
        rows = conn.execute(
            """
            SELECT p.plugin_id, p.name, p.vendor, p.version, p.dev_identifier,
                   p.scanstate, p.enabled, p.subcategories, pm.path
            FROM plugins AS p
            LEFT JOIN plugin_modules AS pm ON p.module_id = pm.module_id
            ORDER BY p.name COLLATE NOCASE, p.plugin_id
            """
        ).fetchall()
    except sqlite3.Error as exc:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message=f"Invalid Live plugin database {resolved.name}: {exc}",
            hint="Pass a valid Ableton Live-plugins-*.db SQLite file.",
            exit_code=ExitCode.INVALID_ARGUMENT,
        ) from exc
    finally:
        conn.close()

    items: list[dict[str, Any]] = []
    for plugin_id, name, vendor, version, dev_id, scanstate, enabled, subcats, mod_path in rows:
        enabled_flag = bool(enabled)
        if not include_disabled and not enabled_flag:
            continue
        plugin_fmt = _plugin_format(dev_id or "")
        if normalized_fmt != "all" and plugin_fmt != normalized_fmt:
            continue
        if needle is not None:
            haystack = " ".join(
                str(part or "") for part in (name, vendor, mod_path, subcats)
            ).lower()
            if needle not in haystack:
                continue
        items.append(
            {
                "plugin_id": plugin_id,
                "name": name,
                "vendor": vendor,
                "version": version,
                "format": plugin_fmt,
                "dev_identifier": dev_id,
                "path": mod_path,
                "enabled": enabled_flag,
                "scanstate": scanstate,
                "subcategories": subcats,
            }
        )

    return {"db_path": str(resolved), "count": len(items), "plugins": items}


def vst3_module_path(db_path: Path | None, class_id: bytes) -> Path | None:
    """The installed module of a VST3 class, from the class ID Live keeps in its plug-in DB."""
    hexed = class_id.hex()
    uuid = "-".join((hexed[:8], hexed[8:12], hexed[12:16], hexed[16:20], hexed[20:]))
    row = _query_one(
        resolve_plugin_db_path(db_path),
        """
        SELECT pm.path FROM plugins AS p
        JOIN plugin_modules AS pm ON p.module_id = pm.module_id
        WHERE p.dev_identifier LIKE 'device:vst3:%' AND lower(p.dev_identifier) LIKE ?
        ORDER BY p.plugin_id DESC LIMIT 1
        """,
        (f"%:{uuid}",),
    )
    return Path(row[0]) if row and row[0] else None


def plugin_module_known(db_path: Path | None, paths: list[str]) -> bool:
    """Whether Live scanned a plug-in module at one of ``paths``.

    Uses ``db_path`` if given, else the newest default DB; False when there is none.
    """
    if db_path is None:
        candidates = _default_db_candidates()
        if not candidates:
            return False
        resolved = candidates[-1]
    else:
        resolved = resolve_plugin_db_path(db_path)
    marks = ", ".join("?" for _ in paths)
    sql = f"SELECT 1 FROM plugin_modules WHERE path IN ({marks}) LIMIT 1"
    return _query_one(resolved, sql, tuple(paths)) is not None


def _query_one(resolved: Path, sql: str, params: tuple[str, ...]) -> tuple[Any, ...] | None:
    conn = sqlite3.connect(f"file:{quote(str(resolved))}?mode=ro", uri=True)
    try:
        return conn.execute(sql, params).fetchone()
    except sqlite3.Error as exc:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message=f"Invalid Live plugin database {resolved.name}: {exc}",
            hint="Pass a valid Ableton Live-plugins-*.db SQLite file.",
            exit_code=ExitCode.INVALID_ARGUMENT,
        ) from exc
    finally:
        conn.close()
