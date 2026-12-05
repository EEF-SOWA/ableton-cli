from __future__ import annotations

import sys
from pathlib import Path
from typing import Any

import pytest

from ableton_cli.errors import AppError
from ableton_cli.live_dialog import click_button, read_live_dialog
from ableton_cli.live_menu import click_menu, header_points
from ableton_cli.live_set import open_set

_DENIED = OSError("execution error: osascript is not allowed assistive access. (1719)")


def _osascript_denied(script: str) -> str:
    raise _DENIED


_RECOVERY_TREE: dict[str, Any] = {
    "role": "window",
    "children": [
        {"role": "statictext", "name": "Live unexpectedly quit. Recover your work?"},
        {"role": "button", "name": "No", "ref_id": "@s1:e2"},
        {"role": "button", "name": "Yes", "ref_id": "@s1:e3"},
    ],
}

_MENU_BAR_TREE: dict[str, Any] = {
    "role": "menubar",
    "children": [{"role": "menubaritem", "name": "Edit", "ref_id": "@s1:e4"}],
}

_EDIT_MENU_TREE: dict[str, Any] = {
    "role": "menu",
    "children": [{"role": "menuitem", "name": "Freeze Track", "ref_id": "@s2:e7"}],
}


def _desktop_with(trees: dict[str, dict[str, Any]], clicks: list[list[str]]):
    def desktop(args: list[str]) -> dict[str, Any]:
        if args[0] == "click":
            clicks.append(args)
            return {}
        surface = args[args.index("--surface") + 1]
        if surface not in trees:
            raise OSError("ELEMENT_NOT_FOUND: no surface")
        return {"tree": trees[surface]}

    return desktop


def test_read_live_dialog_falls_back_to_agent_desktop(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")
    clicks: list[list[str]] = []
    dialog = read_live_dialog(_osascript_denied, _desktop_with({"alert": _RECOVERY_TREE}, clicks))

    assert dialog is not None
    assert dialog.is_recovery
    assert dialog.buttons == ("No", "Yes")
    assert clicks == []


def test_read_live_dialog_stays_none_when_agent_desktop_fails(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")

    assert read_live_dialog(_osascript_denied, _desktop_with({}, [])) is None


def test_click_button_falls_back_to_the_ref_of_the_named_button() -> None:
    clicks: list[list[str]] = []
    click_button("Yes", _osascript_denied, _desktop_with({"alert": _RECOVERY_TREE}, clicks))

    assert clicks == [["click", "@s1:e3"]]


def test_click_menu_falls_back_to_menu_bar_then_item() -> None:
    clicks: list[list[str]] = []
    trees = {"menubar": _MENU_BAR_TREE, "menu": _EDIT_MENU_TREE}
    click_menu("Edit", "Freeze Track", _osascript_denied, _desktop_with(trees, clicks))

    assert clicks == [["click", "@s1:e4"], ["click", "@s2:e7"]]


def test_click_menu_fallback_reports_a_refused_item() -> None:
    def refusing(args: list[str]) -> dict[str, Any]:
        if args[0] == "click" and args[1] == "@s2:e7":
            raise OSError("ACTION_FAILED: actionability_timeout")
        return {"tree": _MENU_BAR_TREE if "menubar" in args else _EDIT_MENU_TREE}

    with pytest.raises(AppError, match="could not be clicked"):
        click_menu("Edit", "Freeze Track", _osascript_denied, refusing)


def _row(name: str, x: float, y: float) -> dict[str, Any]:
    return {"role": "row", "name": name, "bounds": {"x": x, "y": y, "width": 100, "height": 60}}


def _live_windows(tree: dict[str, Any], calls: list[list[str]]):
    # A small plugin window and the main window; the snapshot must target the main one.
    windows = [
        {
            "id": "w-plugin",
            "title": "Serum",
            "bounds": {"x": 0, "y": 0, "width": 400, "height": 300},
        },
        {"id": "w-main", "title": "Idea", "bounds": {"x": 0, "y": 0, "width": 1500, "height": 900}},
    ]

    def desktop(args: list[str]) -> dict[str, Any]:
        calls.append(args)
        return {"windows": windows} if args[0] == "list-windows" else {"tree": tree}

    return desktop


def test_header_points_falls_back_to_rows_of_the_main_window_snapshot() -> None:
    session = {
        "role": "group",
        "name": "Session",
        "children": [
            {
                "role": "outline",
                "children": [
                    _row("Kick", 100, 100),
                    _row("Snare, Frozen", 100, 160),
                    _row("Offscreen", 100, 2000),
                ],
            }
        ],
    }
    arrangement_row = {"role": "group", "name": "Arrangement", "children": [_row("Kick", 900, 100)]}
    calls: list[list[str]] = []
    desktop = _live_windows({"role": "window", "children": [session, arrangement_row]}, calls)

    points = header_points(["Kick", "Snare", "Offscreen"], _osascript_denied, desktop)

    assert points == {"Kick": (150.0, 108.0), "Snare": (150.0, 168.0)}
    assert calls[1][:5] == ["snapshot", "--app", "Live", "--window-id", "w-main"]
    assert "--include-bounds" in calls[1]


def test_header_points_fallback_says_when_the_tree_has_no_track_headers() -> None:
    desktop = _live_windows({"role": "window", "children": []}, [])

    with pytest.raises(AppError, match="not in its accessibility tree"):
        header_points(["Kick"], _osascript_denied, desktop)


def test_header_points_does_not_fall_back_on_other_osascript_errors() -> None:
    def failing(_script: str) -> str:
        raise OSError("Live got an error")

    with pytest.raises(OSError, match="Live got an error"):
        header_points(["Kick"], failing, _live_windows({}, []))


@pytest.mark.parametrize(
    ("title", "opened"),
    [("Idea", True), ("Idea [Song Project]", True), ("Ideas", False), ("Serum", False)],
)
def test_open_set_fallback_matches_the_window_title(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, title: str, opened: bool
) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")

    def osascript(script: str) -> str:
        if "AXDocument" in script:
            raise _DENIED
        return ""  # no dialog showing

    def desktop(args: list[str]) -> dict[str, Any]:
        assert args == ["list-windows", "--app", "Live"]
        return {"windows": [{"id": "w-1", "title": title}]}

    result = open_set(
        str(target),
        run=lambda _c: None,
        osascript=osascript,
        desktop=desktop,
        sleep=lambda _s: None,
        wait_seconds=0,
    )

    assert result["opened"] is opened
