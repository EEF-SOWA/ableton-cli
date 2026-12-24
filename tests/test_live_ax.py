from __future__ import annotations

import json
import re
from types import SimpleNamespace

import pytest

from ableton_cli.errors import AppError, ErrorCode, ErrorDetailReason, ExitCode
from ableton_cli.live_ax import (
    CUE_OUT,
    GROOVE_CHOOSER,
    clear_groove,
    cue_routing_get,
    cue_routing_set,
    gui_fallback_allowed,
)


@pytest.fixture(autouse=True)
def _macos(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_ax.sys", SimpleNamespace(platform="darwin"))


def _no_wait(_seconds: float) -> None:
    return None


class _Chooser:
    """A Live popup chooser: AXPress opens it, Home/Down/Up move, Return commits.

    Moving past the last item lands on Configure..., which opens the Settings window."""

    def __init__(self, items: list[str], current: int = 0) -> None:
        self.items = items
        self.current = current
        self.cursor: int | None = None
        self.settings_open = False

    def press(self) -> None:
        self.cursor = self.current

    def key(self, code: int) -> None:
        assert self.cursor is not None, "keys sent while the popup is closed"
        if code == 115:
            self.cursor = 0
        elif code == 125:
            self.cursor += 1
        elif code == 36:
            if self.cursor < len(self.items):
                self.current = self.cursor
            else:
                self.settings_open = True
            self.cursor = None


class _FakeWindow:
    """Answers the AppleScript live_ax sends to Live's window."""

    def __init__(self, choosers: dict[str, _Chooser], *, hidden: set[str] | None = None) -> None:
        self.choosers = choosers
        self.hidden = hidden or set()
        self.scripts: list[str] = []

    def __call__(self, script: str) -> str:
        self.scripts.append(script)
        if 'window "Settings"' in script:
            opened = [c for c in self.choosers.values() if c.settings_open]
            for chooser in opened:
                chooser.settings_open = False
            return "true" if opened else "false"
        if "key code" in script:
            for code in re.findall(r"key code (\d+)", script):
                for chooser in self.choosers.values():
                    if chooser.cursor is not None:
                        chooser.key(int(code))
            return ""
        match = re.search(r'AXIdentifier" of e\) is "([^"]+)"', script)
        if match:
            identifier = match.group(1)
            chooser = self.choosers.get(identifier)
            if chooser is None or identifier in self.hidden:
                return ""
            if "AXPress" in script:
                chooser.press()
                return "pressed\n"
            return f"={chooser.items[chooser.current]}\n"
        assert "activate" in script, script
        return ""


class _FakeClient:
    def __init__(self, window: _FakeWindow | None = None) -> None:
        self.window = window
        self.calls: list[tuple[str, object]] = []

    def view_show(self, view: str) -> dict[str, object]:
        self.calls.append(("view_show", view))
        if self.window is not None:
            self.window.hidden.discard(CUE_OUT)
        return {"view": view}

    def view_select(self, track_ref: object = None, clip: object = None, **_: object) -> dict:
        self.calls.append(("view_select", (track_ref, clip)))
        return {}

    def lom_call(self, target: dict[str, object], method: str, args: list[object]) -> dict:
        self.calls.append(("lom_call", (target["kind"], method, args)))
        return {}

    def clip_groove_get(self, track: int, clip: int) -> dict[str, object]:
        self.calls.append(("clip_groove_get", (track, clip)))
        return {"track": track, "clip": clip, "has_groove": False}


def _cue_window(current: int = 0, *, hidden: bool = False) -> _FakeWindow:
    return _FakeWindow(
        {CUE_OUT: _Chooser(["1/2", "1", "2"], current)}, hidden={CUE_OUT} if hidden else None
    )


def test_cue_routing_get_reads_cue_out_and_shows_session_view_only_when_needed() -> None:
    window = _cue_window(current=1)
    client = _FakeClient(window)
    assert cue_routing_get(client, osascript=window, sleep=_no_wait) == {
        "routing": "1",
        "available_routings": None,
    }
    assert client.calls == []
    assert not any("AXPress" in s or "key code" in s for s in window.scripts)

    hidden = _cue_window(hidden=True)
    client = _FakeClient(hidden)
    assert cue_routing_get(client, osascript=hidden, sleep=_no_wait)["routing"] == "1/2"
    assert client.calls == [("view_show", "session")]


def test_cue_routing_get_fails_with_a_hint_when_cue_out_is_not_on_screen() -> None:
    window = _cue_window(hidden=True)
    with pytest.raises(AppError) as exc:
        cue_routing_get(_FakeClient(), osascript=window, sleep=_no_wait)
    assert exc.value.exit_code == ExitCode.EXECUTION_FAILED
    assert "Cue Out" in exc.value.message
    assert "View > In/Out" in (exc.value.hint or "")


def test_cue_routing_set_steps_down_until_live_shows_the_target() -> None:
    window = _cue_window(current=0)
    result = cue_routing_set(_FakeClient(window), "2", osascript=window, sleep=_no_wait)
    assert result == {"routing": "2", "available_routings": None}
    assert window.choosers[CUE_OUT].current == 2
    keys = [s for s in window.scripts if "key code" in s]
    assert [re.findall(r"key code (\d+)", s) for s in keys] == [
        ["115", "36"],
        ["115", "125", "36"],
        ["115", "125", "125", "36"],
    ]
    # Live is brought to the front before any key is sent.
    first_key = window.scripts.index(keys[0])
    assert any("activate" in s for s in window.scripts[:first_key])


def test_cue_routing_set_to_the_current_value_changes_nothing() -> None:
    window = _cue_window(current=1)
    assert cue_routing_set(_FakeClient(window), "1", osascript=window, sleep=_no_wait) == {
        "routing": "1",
        "available_routings": None,
    }
    assert not any("AXPress" in s for s in window.scripts)


def test_cue_routing_set_unknown_name_closes_settings_restores_and_lists_values() -> None:
    window = _cue_window(current=1)
    with pytest.raises(AppError) as exc:
        cue_routing_set(_FakeClient(window), "Ext. Out", osascript=window, sleep=_no_wait)
    assert exc.value.error_code == ErrorCode.INVALID_ARGUMENT
    assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT
    assert exc.value.message == "Unsupported cue routing: Ext. Out"
    assert exc.value.hint == "Use one of the exact routing names: 1/2, 1, 2"
    chooser = window.choosers[CUE_OUT]
    assert chooser.current == 1
    assert not chooser.settings_open


def test_gui_fallback_only_for_not_supported_outside_headless(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    unsupported = AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message="x",
        details={"reason": ErrorDetailReason.NOT_SUPPORTED_BY_LIVE_API.value},
    )
    other = AppError(error_code=ErrorCode.INVALID_ARGUMENT, message="x")
    assert gui_fallback_allowed(unsupported, headless=False)
    assert not gui_fallback_allowed(unsupported, headless=True)
    assert not gui_fallback_allowed(other, headless=False)
    monkeypatch.setattr("ableton_cli.live_ax.sys", SimpleNamespace(platform="linux"))
    assert not gui_fallback_allowed(unsupported, headless=False)


def test_clear_groove_focuses_the_clip_picks_none_and_reads_back() -> None:
    window = _FakeWindow({GROOVE_CHOOSER: _Chooser(["None", "Swing 16-55"], current=1)})
    client = _FakeClient()
    result = clear_groove(client, 2, 3, osascript=window, sleep=_no_wait)
    assert result == {"track": 2, "clip": 3, "has_groove": False}
    assert window.choosers[GROOVE_CHOOSER].current == 0
    assert client.calls == [
        ("view_select", ({"mode": "index", "index": 2}, 3)),
        ("lom_call", ("application", "focus_view", ["Detail/Clip"])),
        ("clip_groove_get", (2, 3)),
    ]


def test_clear_groove_fails_when_the_chooser_is_not_on_screen() -> None:
    window = _FakeWindow({})
    with pytest.raises(AppError) as exc:
        clear_groove(_FakeClient(), 0, 0, osascript=window, sleep=_no_wait)
    assert "groove chooser" in exc.value.message


class _UnsupportedClient(_FakeClient):
    def _unsupported(self, *_: object) -> dict[str, object]:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message="Cue routing API is not available in Live API",
            hint="Use a Live version exposing cue routing properties.",
            exit_code=ExitCode.INVALID_ARGUMENT,
            details={"reason": "not_supported_by_live_api"},
        )

    mixer_cue_routing_get = _unsupported
    mixer_cue_routing_set = _unsupported
    clip_groove_clear = _unsupported


def test_cli_falls_back_to_the_window_unless_headless(
    runner, cli_app, monkeypatch: pytest.MonkeyPatch
) -> None:
    from ableton_cli.commands import clip, mixer
    from ableton_cli.commands.clip import _groove_commands

    monkeypatch.setattr(mixer, "get_client", lambda _ctx: _UnsupportedClient())
    monkeypatch.setattr(clip, "get_client", lambda _ctx: _UnsupportedClient())
    monkeypatch.setattr(
        mixer, "cue_routing_set", lambda _c, routing: {"routing": routing, "available_routings": []}
    )
    monkeypatch.setattr(
        _groove_commands,
        "clear_groove",
        lambda _c, track, clip: {"track": track, "clip": clip, "has_groove": False},
    )

    res = runner.invoke(cli_app, ["--output", "json", "mixer", "cue-routing", "set", "2"])
    assert res.exit_code == 0, res.stdout
    assert json.loads(res.stdout)["result"]["routing"] == "2"
    res = runner.invoke(cli_app, ["--output", "json", "clip", "groove", "clear", "1", "2"])
    assert res.exit_code == 0, res.stdout
    assert json.loads(res.stdout)["result"]["has_groove"] is False

    for argv in (["mixer", "cue-routing", "set", "2"], ["clip", "groove", "clear", "1", "2"]):
        res = runner.invoke(cli_app, ["--output", "json", "--headless", *argv])
        assert res.exit_code == ExitCode.INVALID_ARGUMENT.value
        error = json.loads(res.stdout)["error"]
        assert error["details"]["reason"] == "not_supported_by_live_api"


def test_cue_routing_set_stops_when_live_loses_the_front() -> None:
    window = _cue_window()

    def osascript(script: str) -> str:
        if "key code" in script:
            assert script.count("frontmost of process") == script.count("key code")
            return "not_frontmost\n"
        return window(script)

    with pytest.raises(AppError, match="not the frontmost app"):
        cue_routing_set(_FakeClient(window), "2", osascript=osascript, sleep=_no_wait)


def test_cue_routing_set_restores_and_times_out_at_the_deadline() -> None:
    window = _cue_window(current=0)
    ticks = iter([0.0, 1.0, 2.0, 1000.0])
    with pytest.raises(AppError) as exc:
        cue_routing_set(
            _FakeClient(window),
            "2",
            osascript=window,
            sleep=_no_wait,
            clock=lambda: next(ticks),
        )
    assert exc.value.error_code == ErrorCode.TIMEOUT
    assert exc.value.details["seen"] == ["1/2", "1"]
    assert window.choosers[CUE_OUT].current == 0


def test_cue_routing_set_names_the_original_when_the_walk_breaks() -> None:
    window = _cue_window(current=2)

    def osascript(script: str) -> str:
        if script.count("key code") == 3:
            return "not_frontmost\n"
        return window(script)

    with pytest.raises(AppError, match="not the frontmost app") as exc:
        cue_routing_set(_FakeClient(window), "Ext. Out", osascript=osascript, sleep=_no_wait)
    assert exc.value.details == {"original": "2", "seen": ["1/2"]}
