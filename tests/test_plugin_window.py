from __future__ import annotations

import pytest

from ableton_cli.errors import AppError
from ableton_cli.plugin_window import open_plugin_window, toggle_plugin_window
from ableton_cli.screenshot import WindowInfo

OPEN = [WindowInfo(number=1, owner="Live", title="Silk/5-Audio", x=0, y=0, width=600, height=400)]
MAIN = [WindowInfo(number=1, owner="Live", title="Set", x=0, y=38, width=1800, height=1072)]


class _Recorder:
    def __init__(self, windows_before: list[WindowInfo], windows_after: list[WindowInfo]) -> None:
        self.states = [windows_before, windows_after]
        self.posted = 0
        self.activated: list[str] = []

    def list_windows(self) -> list[WindowInfo]:
        return self.states.pop(0) if len(self.states) > 1 else self.states[0]

    def activate(self, app: str) -> None:
        self.activated.append(app)

    def post(self) -> None:
        self.posted += 1


def _toggle(recorder: _Recorder, device: str = "Silk") -> dict:
    return toggle_plugin_window(
        device,
        list_windows=recorder.list_windows,
        activate=recorder.activate,
        post=recorder.post,
        sleep=lambda _seconds: None,
        platform="darwin",
    )


def test_toggle_opens_a_closed_plugin_window() -> None:
    recorder = _Recorder(MAIN, OPEN)

    result = _toggle(recorder)

    assert recorder.activated == ["Ableton Live 12 Suite"]
    assert recorder.posted == 1
    assert result == {"device": "Silk", "open_before": False, "open_after": True, "changed": True}


def test_toggle_closes_an_open_plugin_window() -> None:
    recorder = _Recorder(OPEN, MAIN)

    result = _toggle(recorder)

    assert result["open_before"] is True
    assert result["open_after"] is False
    assert result["changed"] is True


def test_toggle_waits_for_a_slow_plugin_window() -> None:
    recorder = _Recorder(MAIN, OPEN)
    recorder.states = [MAIN, MAIN, MAIN, OPEN]

    result = _toggle(recorder, device="silk")

    assert recorder.posted == 1
    assert result["open_after"] is True


def test_toggle_reports_no_change_with_permission_hint() -> None:
    recorder = _Recorder(MAIN, MAIN)

    with pytest.raises(AppError) as excinfo:
        _toggle(recorder)

    assert excinfo.value.error_code == "INTERNAL_ERROR"
    hint = excinfo.value.hint or ""
    assert "Accessibility" in hint
    assert "Select the device" in hint
    assert "plugin-window open" in hint


def test_toggle_matches_device_name_case_insensitively() -> None:
    recorder = _Recorder(MAIN, OPEN)

    result = _toggle(recorder, device="silk")

    assert result["open_after"] is True


def test_toggle_rejects_other_platforms() -> None:
    with pytest.raises(AppError) as excinfo:
        toggle_plugin_window(
            "Silk",
            list_windows=lambda: [],
            activate=lambda _app: None,
            post=lambda: None,
            sleep=lambda _seconds: None,
            platform="linux",
        )

    assert excinfo.value.error_code == "UNSUPPORTED_OS"


class _ViewClient:
    def __init__(self) -> None:
        self.calls: list[tuple] = []

    def view_show(self, view: str) -> dict:
        self.calls.append(("view_show", view))
        return {"view": view}

    def view_select(self, track_ref=None, device_ref=None) -> dict:  # noqa: ANN001
        self.calls.append(("view_select", track_ref["index"], device_ref["index"]))
        return {}

    def device_parameters_list(self, track_ref=None, device_ref=None) -> dict:  # noqa: ANN001
        self.calls.append(("device_parameters_list", track_ref["index"], device_ref["index"]))
        return {"device_name": "Silk", "parameters": []}

    def tracks_list(self) -> dict:
        names = ["1-Audio", "2-Audio", "5-Audio"]
        return {"tracks": [{"index": i, "name": name} for i, name in enumerate(names)]}


def _open(press, client: _ViewClient | None = None, list_windows=lambda: MAIN) -> dict:  # noqa: ANN001
    return open_plugin_window(
        client or _ViewClient(),
        2,
        1,
        list_windows=list_windows,
        activate=lambda _app: None,
        press=press,
        sleep=lambda _seconds: None,
        platform="darwin",
    )


def test_open_shows_the_device_then_presses_its_wrench() -> None:
    client = _ViewClient()
    pressed: list[str] = []

    result = _open(lambda identifier: pressed.append(identifier) or "pressed", client)

    assert client.calls == [
        ("view_show", "detail_device"),
        ("view_select", 2, 1),
        ("device_parameters_list", 2, 1),
    ]
    assert pressed == ["TrackView.Device[1].TitleBar.PluginEdit"]
    assert result == {"track_index": 2, "device_index": 1, "pressed": True, "already_open": False}


def test_open_leaves_a_visible_window_alone() -> None:
    pressed: list[str] = []

    result = _open(
        lambda identifier: pressed.append(identifier) or "pressed", list_windows=lambda: OPEN
    )

    assert pressed == []
    assert result == {"track_index": 2, "device_index": 1, "pressed": False, "already_open": True}


def test_open_presses_when_only_another_track_shows_the_same_plugin() -> None:
    other = [
        WindowInfo(number=2, owner="Live", title="Silk/2-Audio", x=0, y=0, width=600, height=400)
    ]
    pressed: list[str] = []

    result = _open(
        lambda identifier: pressed.append(identifier) or "pressed", list_windows=lambda: other
    )

    assert len(pressed) == 1
    assert result["already_open"] is False


def test_open_shows_a_hidden_window_whose_wrench_is_still_on() -> None:
    # Command+Option+P hid the window but left the wrench on; the press shows it again.
    pressed: list[str] = []
    recorder = _Recorder(MAIN, OPEN)

    result = _open(
        lambda identifier: pressed.append(identifier) or "pressed_on",
        list_windows=recorder.list_windows,
    )

    assert len(pressed) == 1
    assert result == {"track_index": 2, "device_index": 1, "pressed": True, "already_open": False}


def test_open_presses_again_when_the_first_press_only_turned_the_wrench_off() -> None:
    outcomes = ["pressed_on", "pressed"]
    pressed: list[str] = []

    result = _open(lambda identifier: pressed.append(identifier) or outcomes.pop(0))

    assert pressed == ["TrackView.Device[1].TitleBar.PluginEdit"] * 2
    assert result == {"track_index": 2, "device_index": 1, "pressed": True, "already_open": False}


@pytest.mark.parametrize(
    "press", [lambda _i: "", lambda _i: (_ for _ in ()).throw(OSError("denied"))]
)
def test_open_names_the_manual_step_when_the_wrench_is_not_reachable(press) -> None:  # noqa: ANN001
    with pytest.raises(AppError) as excinfo:
        _open(press)

    assert "click the wrench" in excinfo.value.hint
    assert excinfo.value.details["ax_identifier"] == "TrackView.Device[1].TitleBar.PluginEdit"


def test_open_is_macos_only() -> None:
    with pytest.raises(AppError) as excinfo:
        open_plugin_window(_ViewClient(), 0, 0, platform="linux")

    assert excinfo.value.error_code == "UNSUPPORTED_OS"


@pytest.mark.parametrize(
    "argv",
    [
        ["--headless", "--output", "json", "plugin-window", "toggle", "--device", "Serum"],
        [
            "--headless",
            "--output",
            "json",
            "plugin-window",
            "open",
            "--track-index",
            "0",
            "--device-index",
            "0",
        ],
    ],
)
def test_plugin_window_rejects_headless_mode(runner, cli_app, argv: list[str]) -> None:
    import json

    result = runner.invoke(cli_app, argv)
    assert result.exit_code == 2, result.stdout
    payload = json.loads(result.stdout)
    assert payload["ok"] is False
    assert payload["error"]["code"] == "INVALID_ARGUMENT"
    assert "--headless" in payload["error"]["message"]


@pytest.mark.parametrize("device", ["", "  "])
def test_toggle_rejects_an_empty_device_before_any_key(device: str) -> None:
    recorder = _Recorder(MAIN, OPEN)
    with pytest.raises(AppError) as excinfo:
        _toggle(recorder, device=device)
    assert excinfo.value.error_code == "INVALID_ARGUMENT"
    assert recorder.posted == 0


def test_windows_of_other_apps_do_not_count_as_the_plugin() -> None:
    tab = [OPEN[0]._replace(owner="Safari")]
    result = _toggle(_Recorder(tab, tab + OPEN))
    assert result["open_before"] is False
    assert result["open_after"] is True


def test_the_shortcut_is_not_posted_unless_live_is_in_front(monkeypatch) -> None:  # noqa: ANN001
    from ableton_cli import plugin_window

    def behind() -> None:
        raise AppError(error_code="INTERNAL_ERROR", message="behind")

    def no_library(_path: str) -> None:
        raise AssertionError("must not post keys")

    monkeypatch.setattr(plugin_window, "require_frontmost", behind)
    monkeypatch.setattr(plugin_window.ctypes, "CDLL", no_library)
    with pytest.raises(AppError, match="behind"):
        plugin_window._post_command_option_p()
