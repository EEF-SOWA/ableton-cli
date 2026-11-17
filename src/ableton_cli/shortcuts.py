"""Look up Ableton Live keyboard shortcuts from the imported manual table."""

from __future__ import annotations

import re
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .errors import AppError, ErrorCode, ExitCode

_PACKAGE_DIR = Path(__file__).resolve().parent
_BUNDLED_FILE = _PACKAGE_DIR / "_bundled" / "shortcuts.md"
_REPO_FILE = _PACKAGE_DIR.parents[1] / "docs" / "shortcuts.md"

_SECTION_PATTERN = re.compile(r"^## (.+)$")
_ROW_PATTERN = re.compile(r"^\|([^|]+)\|([^|]+)\|([^|]+)\|$")


@dataclass(frozen=True, slots=True)
class Shortcut:
    section: str
    action: str
    windows: str
    mac: str

    def to_dict(self) -> dict[str, str]:
        return {
            "section": self.section,
            "action": self.action,
            "windows": self.windows,
            "mac": self.mac,
        }


def shortcuts_file() -> Path:
    return _BUNDLED_FILE if _BUNDLED_FILE.exists() else _REPO_FILE


def load_shortcuts(path: Path | None = None) -> list[Shortcut]:
    source = path or shortcuts_file()
    if not source.exists():
        raise AppError(
            error_code=ErrorCode.SKILL_SOURCE_NOT_FOUND,
            message=f"shortcut table not found: {source}",
            hint="Reinstall ableton-cli, or restore docs/shortcuts.md in the repository.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )

    shortcuts: list[Shortcut] = []
    section = ""
    for line in source.read_text(encoding="utf-8").splitlines():
        heading = _SECTION_PATTERN.match(line)
        if heading:
            section = heading.group(1).strip()
            continue
        row = _ROW_PATTERN.match(line)
        if not row or not section:
            continue
        action, windows, mac = (cell.strip() for cell in row.groups())
        if action in {"Action", "---"}:
            continue
        shortcuts.append(Shortcut(section=section, action=action, windows=windows, mac=mac))
    return shortcuts


def _normalize(value: str) -> str:
    return re.sub(r"[^a-z0-9]", "", value.casefold())


def search_shortcuts(
    *,
    query: str | None = None,
    section: str | None = None,
    limit: int | None = None,
    shortcuts: list[Shortcut] | None = None,
) -> dict[str, Any]:
    rows = load_shortcuts() if shortcuts is None else shortcuts
    needle = _normalize(query) if query else ""
    wanted_section = section.casefold() if section else None

    matched = [
        shortcut
        for shortcut in rows
        if (not wanted_section or wanted_section in shortcut.section.casefold())
        and (
            not needle
            or needle in _normalize(f"{shortcut.action} {shortcut.windows} {shortcut.mac}")
        )
    ]
    limited = matched if limit is None else matched[:limit]
    return {
        "query": query,
        "section": section,
        "total_matches": len(matched),
        "returned": len(limited),
        "has_more": len(limited) < len(matched),
        "shortcuts": [shortcut.to_dict() for shortcut in limited],
    }
