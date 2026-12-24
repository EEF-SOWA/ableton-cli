from __future__ import annotations

import json
from types import SimpleNamespace

import pytest

from ableton_cli.errors import AppError, ExitCode
from ableton_cli.live_menu import (
    bounce_track,
    clip_to_midi,
    flatten_track,
    freeze_track,
    list_menu_items,
    run_menu_item,
)
from tests.test_live_menu import _FakeLive, _live, _no_wait

# Kick sits at (150, 108), Snare at (150, 168), Hat at (150, 228) in _HEADERS.
_SNARE = (150.0, 168.0)


@pytest.fixture(autouse=True)
def _macos(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_menu.sys", SimpleNamespace(platform="darwin"))
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="darwin"))


class _Recorder:
    """Records header clicks and menu clicks in order, so tests can check the sequence."""

    def __init__(self, client: _FakeLive) -> None:
        self.events: list[object] = []
        self._base = _live(client)

    def click(self, points: list[tuple[float, float]]) -> None:
        self.events.append(("header", points[0]))

    def osascript(self, script: str) -> str:
        if "click menu item" in script:
            self.events.append(("menu", script.split('"')[3]))
        return self._base(script)


def _run(call, client: _FakeLive, **kwargs: object) -> list[object]:  # noqa: ANN001
    rec = _Recorder(client)
    call(client, osascript=rec.osascript, click=rec.click, sleep=_no_wait, **kwargs)
    return rec.events


def test_bounce_clicks_the_requested_header_before_the_menu() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])

    events = _run(lambda c, **kw: bounce_track(c, 1, **kw), client)

    assert events == [("header", _SNARE), ("menu", "Bounce Track in Place")]


def test_freeze_clicks_the_requested_header_before_the_menu() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])

    events = _run(lambda c, **kw: freeze_track(c, 1, **kw), client)

    assert events == [("header", _SNARE), ("menu", "Freeze Track")]


def test_to_midi_clicks_the_header_then_selects_the_clip_before_the_menu() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])

    events = _run(lambda c, **kw: clip_to_midi(c, "slice", 1, 3, **kw), client)

    assert events == [("header", _SNARE), ("menu", "Slice to New MIDI Track")]
    # the clip is selected last, so the header click cannot drop it
    assert client.selected[-1] == ({"mode": "index", "index": 1}, 3)
    # the header click takes keyboard focus off the clip; the Convert items need it there
    assert client.focused == ["Detail/Clip"]


def test_run_with_track_clicks_the_header_before_the_menu() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])

    events = _run(lambda c, **kw: run_menu_item(c, "Edit", "Duplicate", 1, **kw), client)

    assert events == [("header", _SNARE), ("menu", "Duplicate")]


def test_run_without_track_only_clicks_the_menu() -> None:
    client = _FakeLive(["Kick"])

    events = _run(lambda c, **kw: run_menu_item(c, "File", "Save Live Set", **kw), client)

    assert events == [("menu", "Save Live Set")]
    assert client.selected == []


@pytest.mark.parametrize("item", ["Bounce Track in Place", "Flatten", "Delete Track"])
def test_run_requires_yes_for_destructive_items(item: str) -> None:
    client = _FakeLive(["Kick"])
    rec = _Recorder(client)

    with pytest.raises(AppError) as exc:
        run_menu_item(client, "Edit", item, 0, osascript=rec.osascript, click=rec.click)

    assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT
    assert "--yes" in exc.value.message
    assert rec.events == []


def test_run_with_yes_allows_a_destructive_item() -> None:
    client = _FakeLive(["Kick"])

    events = _run(lambda c, **kw: run_menu_item(c, "Edit", "Flatten", 0, True, **kw), client)

    assert events == [("header", (150.0, 108.0)), ("menu", "Flatten")]


def test_run_fails_when_the_item_is_greyed_out() -> None:
    client = _FakeLive(["Kick"])
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        return "false" if "get enabled of" in script else ""

    with pytest.raises(AppError) as exc:
        run_menu_item(client, "Edit", "Duplicate", osascript=osascript, sleep=_no_wait)

    assert "not available" in exc.value.message
    assert not any("click menu item" in s for s in scripts)


def test_run_closes_a_refusal_dialog_and_reports_it() -> None:
    client = _FakeLive(["Kick"])
    clicked: list[str] = []
    state = {"dialog": "T|Nothing is selected.\nB|OK\n"}

    def osascript(script: str) -> str:
        if "get enabled of" in script:
            return "true"
        if 'description is "OK"' in script:
            clicked.append("OK")
            state["dialog"] = ""
            return ""
        if "static text" in script:
            return state["dialog"]
        return ""

    with pytest.raises(AppError) as exc:
        run_menu_item(client, "Edit", "Duplicate", osascript=osascript, sleep=_no_wait)

    assert "Nothing is selected" in exc.value.message
    assert clicked == ["OK"]


@pytest.mark.parametrize("bad_track", [-1, 3])
def test_selecting_a_track_outside_the_set_never_clicks(bad_track: int) -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])
    rec = _Recorder(client)

    with pytest.raises(AppError) as exc:
        bounce_track(client, bad_track, osascript=rec.osascript, click=rec.click, sleep=_no_wait)

    assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT
    assert rec.events == []


def test_duplicate_track_names_are_refused_before_any_click() -> None:
    client = _FakeLive(["Pad", "Pad", "Lead"])
    rec = _Recorder(client)

    with pytest.raises(AppError) as exc:
        bounce_track(client, 1, osascript=rec.osascript, click=rec.click, sleep=_no_wait)

    assert "unique" in exc.value.message
    assert rec.events == []


def test_run_rejects_quotes_in_menu_or_item() -> None:
    client = _FakeLive(["Kick"])

    with pytest.raises(AppError) as exc:
        run_menu_item(client, "Edit", 'x" & (do shell script "id") & "', osascript=lambda _s: "")

    assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT


def test_list_parses_items_and_skips_malformed_lines() -> None:
    seen: list[str] = []

    def osascript(script: str) -> str:
        seen.append(script)
        return "Edit|Undo|true\nEdit|Group Tracks|false\nFile|Save Live Set|true\n"

    result = list_menu_items(osascript=osascript)

    assert result["items"][1] == {"menu": "Edit", "item": "Group Tracks", "enabled": False}
    assert len(result["items"]) == 3
    assert "menu bar items of menu bar 1" in seen[0]


def test_list_one_menu_targets_it_and_reports_an_unknown_one() -> None:
    seen: list[str] = []

    def osascript(script: str) -> str:
        seen.append(script)
        return ""

    with pytest.raises(AppError) as exc:
        list_menu_items("Nope", osascript=osascript)

    assert 'menu bar item "Nope"' in seen[0]
    assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT


def test_cli_run_destructive_item_without_yes_exits_2(runner, cli_app) -> None:  # noqa: ANN001
    result = runner.invoke(
        cli_app, ["--output", "json", "live-menu", "run", "Edit", "Flatten", "--track", "0"]
    )

    assert result.exit_code == ExitCode.INVALID_ARGUMENT.value, result.stdout
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"


def test_headless_to_midi_focuses_the_clip_view_without_clicks() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])

    events = _run(lambda c, **kw: clip_to_midi(c, "drums", 1, 2, headless=True, **kw), client)

    assert events == [("menu", "Convert Drums to New MIDI Track")]
    assert client.selected[-1] == ({"mode": "index", "index": 1}, 2)
    assert client.focused == ["Detail/Clip"]


@pytest.mark.parametrize(
    "item",
    [
        "Save Live Set As...",
        "Save Live Set As Default Set...",
        "New Live Set",
        "Quit Live",
        "Cut",
        "Crop Clip(s)",
        "Consolidate",
        "Revert",
    ],
)
def test_run_requires_yes_for_items_that_replace_or_discard(item: str) -> None:
    with pytest.raises(AppError) as exc:
        run_menu_item(_FakeLive(["Kick"]), "File", item, osascript=lambda _s: "")
    assert "--yes" in exc.value.message


def test_run_matches_guarded_words_at_a_word_start_only() -> None:
    client = _FakeLive(["Kick"])
    events = _run(lambda c, **kw: run_menu_item(c, "Help", "Keyboard Shortcuts", **kw), client)
    assert events == [("menu", "Keyboard Shortcuts")]


@pytest.mark.parametrize("label", ["Undo\nx", "Undo\rx"])
def test_run_rejects_line_breaks(label: str) -> None:
    with pytest.raises(AppError) as exc:
        run_menu_item(_FakeLive(["Kick"]), "Edit", label, osascript=lambda _s: "")
    assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT


@pytest.mark.parametrize(
    "call",
    [
        lambda c, **kw: bounce_track(c, 1, **kw),
        lambda c, **kw: flatten_track(c, 1, **kw),
        lambda c, **kw: clip_to_midi(c, "slice", 1, 0, **kw),
        lambda c, **kw: run_menu_item(c, "Edit", "Duplicate", **kw),
    ],
)
def test_an_unreadable_window_after_the_click_is_not_an_error(call) -> None:  # noqa: ANN001
    client = _FakeLive(["Kick", "Snare", "Hat"])
    rec = _Recorder(client)

    def osascript(script: str) -> str:
        if "static text" in script:
            raise AppError(error_code="TIMEOUT", message="slow")
        if "click menu item" in script:
            client.frozen_on_poll = 10**6  # flattened: no longer frozen
        return rec.osascript(script)

    result = call(client, osascript=osascript, click=rec.click, sleep=_no_wait)

    assert result["dialog_state_unknown"] is True
    assert result["dialog"] is None
    assert "Check Live before running this again" in result["note"]
    assert len([e for e in rec.events if e[0] == "menu"]) == 1


def test_a_menu_click_that_times_out_does_not_suggest_a_retry() -> None:
    def osascript(script: str) -> str:
        if "click menu item" in script:
            raise AppError(error_code="TIMEOUT", message="slow", hint="then retry")
        return "true"

    with pytest.raises(AppError) as exc:
        run_menu_item(_FakeLive(["Kick"]), "Edit", "Duplicate", osascript=osascript)
    assert exc.value.details["click_state_unknown"] is True
    assert "may have gone through" in exc.value.hint
