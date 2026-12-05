from __future__ import annotations

import sys
from typing import Any

import pytest

from ableton_cli.errors import AppError
from ableton_cli.live_dialog import click_button, read_live_dialog
from ableton_cli.live_menu import click_menu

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
