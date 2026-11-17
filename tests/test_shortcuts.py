from __future__ import annotations

from pathlib import Path

import pytest

from ableton_cli.errors import AppError
from ableton_cli.shortcuts import load_shortcuts, search_shortcuts


def _table(tmp_path: Path) -> Path:
    path = tmp_path / "shortcuts.md"
    path.write_text(
        "\n".join(
            [
                "# Shortcuts",
                "",
                "## 42.1 Showing and Hiding Views",
                "",
                "| Action | Windows | Mac |",
                "| --- | --- | --- |",
                "| Hide/Show Browser | Ctrl + Alt + B | Cmd + Option + B |",
                "| Toggle Session/Arrangement View | Tab | Tab |",
                "",
                "## 42.7 Browse",
                "",
                "| Action | Windows | Mac |",
                "| --- | --- | --- |",
                "| Toggle Hot-Swap Mode | Q | Q |",
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    return path


def test_load_shortcuts_reads_sections_and_rows(tmp_path: Path) -> None:
    shortcuts = load_shortcuts(_table(tmp_path))

    assert [shortcut.action for shortcut in shortcuts] == [
        "Hide/Show Browser",
        "Toggle Session/Arrangement View",
        "Toggle Hot-Swap Mode",
    ]
    assert shortcuts[0].section == "42.1 Showing and Hiding Views"
    assert shortcuts[0].mac == "Cmd + Option + B"


def test_search_matches_key_names_without_spacing(tmp_path: Path) -> None:
    result = search_shortcuts(query="cmdoptionb", shortcuts=load_shortcuts(_table(tmp_path)))

    assert result["total_matches"] == 1
    assert result["shortcuts"][0]["action"] == "Hide/Show Browser"


def test_search_filters_by_section_and_limit(tmp_path: Path) -> None:
    shortcuts = load_shortcuts(_table(tmp_path))

    by_section = search_shortcuts(section="42.7", shortcuts=shortcuts)
    limited = search_shortcuts(limit=1, shortcuts=shortcuts)

    assert [row["action"] for row in by_section["shortcuts"]] == ["Toggle Hot-Swap Mode"]
    assert limited["returned"] == 1
    assert limited["total_matches"] == 3
    assert limited["has_more"] is True


def test_search_returns_every_row_without_filters(tmp_path: Path) -> None:
    result = search_shortcuts(shortcuts=load_shortcuts(_table(tmp_path)))

    assert result["returned"] == 3
    assert result["has_more"] is False


def test_missing_table_raises(tmp_path: Path) -> None:
    with pytest.raises(AppError) as excinfo:
        load_shortcuts(tmp_path / "absent.md")

    assert excinfo.value.error_code == "SKILL_SOURCE_NOT_FOUND"


def test_repository_table_is_imported() -> None:
    shortcuts = load_shortcuts()

    assert len(shortcuts) > 200
    assert any(shortcut.mac == "Cmd + S" for shortcut in shortcuts)
