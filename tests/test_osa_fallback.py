from __future__ import annotations

import json
import sys
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from ableton_cli.errors import AppError
from ableton_cli.live_dialog import click_button, read_live_dialog
from ableton_cli.live_menu import click_menu, freeze_track, group_tracks, ungroup_track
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


class _Client:
    """The Remote Script calls a live-menu command makes, recorded."""

    def __init__(self, names: list[str]) -> None:
        self.names = names
        self.selected: list[object] = []
        self.frozen = False

    def tracks_list(self) -> dict[str, Any]:
        return {"tracks": [{"index": i, "name": n} for i, n in enumerate(self.names)]}

    def view_show(self, _view: str) -> dict[str, Any]:
        return {}

    def view_select(self, track_ref: object = None, **_: object) -> dict[str, Any]:
        self.selected.append(track_ref)
        return {}

    def lom_get(self, **_: object) -> dict[str, Any]:
        return {"values": {"is_frozen": True, "is_foldable": True}}


def _run_agent_desktop_as(desktop, monkeypatch: pytest.MonkeyPatch) -> None:
    """Route the real agent-desktop wrapper to a fake, for functions that do not take one."""

    def run(command: list[str], **_: object) -> SimpleNamespace:
        try:
            envelope = {"ok": True, "data": desktop(command[1:])}
        except OSError as error:
            envelope = {"ok": False, "error": {"code": "FAILED", "message": str(error)}}
        return SimpleNamespace(stdout=json.dumps(envelope), stderr="")

    monkeypatch.setattr("ableton_cli.live_dialog.subprocess.run", run)


def _osascript_denied_for_system_events(script: str) -> str:
    if "System Events" in script:
        raise _DENIED
    return ""  # activate


def test_freeze_without_accessibility_selects_by_view_select_then_clicks_the_menu(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")
    clicks: list[list[str]] = []
    trees = {"menubar": _MENU_BAR_TREE, "menu": _EDIT_MENU_TREE}
    _run_agent_desktop_as(_desktop_with(trees, clicks), monkeypatch)
    client = _Client(["Kick", "Snare"])
    header_clicks: list[list[tuple[float, float]]] = []

    result = freeze_track(
        client,
        1,
        osascript=_osascript_denied_for_system_events,
        click=header_clicks.append,
        sleep=lambda _s: None,
    )

    assert result == {"track": 1, "frozen": True}
    assert client.selected == [{"mode": "index", "index": 1}]
    assert header_clicks == []
    assert clicks == [["click", "@s1:e4"], ["click", "@s2:e7"]]


def test_ungroup_without_accessibility_selects_by_view_select_then_clicks_the_menu(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")
    clicks: list[list[str]] = []
    menu = {
        "role": "menu",
        "children": [{"role": "menuitem", "name": "Ungroup Tracks", "ref_id": "@s2:e8"}],
    }
    _run_agent_desktop_as(
        _desktop_with({"menubar": _MENU_BAR_TREE, "menu": menu}, clicks), monkeypatch
    )
    client = _Client(["Group", "Kick"])

    result = ungroup_track(
        client,
        0,
        osascript=_osascript_denied_for_system_events,
        click=lambda _p: None,
        sleep=lambda _s: None,
    )

    assert result["ungrouped"] == 0
    assert client.selected == [{"mode": "index", "index": 0}]
    assert clicks == [["click", "@s1:e4"], ["click", "@s2:e8"]]


def test_group_without_accessibility_says_it_needs_the_grant(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")
    _run_agent_desktop_as(_desktop_with({}, []), monkeypatch)

    with pytest.raises(AppError, match="needs Accessibility permission"):
        group_tracks(
            _Client(["Kick", "Snare"]),
            0,
            1,
            osascript=_osascript_denied_for_system_events,
            click=lambda _p: None,
            sleep=lambda _s: None,
        )


def test_freeze_does_not_fall_back_on_other_header_errors(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sys, "platform", "darwin")
    clicks: list[list[str]] = []
    _run_agent_desktop_as(_desktop_with({}, clicks), monkeypatch)

    def failing(script: str) -> str:
        if "System Events" in script:
            raise OSError("Live got an error")
        return ""

    with pytest.raises(OSError, match="Live got an error"):
        freeze_track(
            _Client(["Kick"]), 0, osascript=failing, click=lambda _p: None, sleep=lambda _s: None
        )
    assert clicks == []


@pytest.mark.parametrize(
    ("title", "opened"),
    [("Idea", True), ("Ideas", False), ("Idea [Song Project]", False), ("Serum", False)],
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

    def desktop(args: list[str]) -> list[dict[str, Any]]:
        assert args == ["list-windows", "--app", "Live"]
        return [
            {
                "accessible": True,
                "app_name": "Live",
                "bounds": {"height": 950.0, "width": 1512.0, "x": 0.0, "y": 32.0},
                "id": "w-115",
                "is_focused": False,
                "minimized": False,
                "pid": 456,
                "title": title,
                "visible": True,
            }
        ]

    result = open_set(
        str(target),
        run=lambda _c: None,
        osascript=osascript,
        desktop=desktop,
        sleep=lambda _s: None,
        wait_seconds=0,
    )

    assert result["opened"] is opened
