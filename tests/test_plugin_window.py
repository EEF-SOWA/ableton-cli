from __future__ import annotations

import pytest

from ableton_cli.errors import AppError
from ableton_cli.plugin_window import toggle_plugin_window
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
    assert "wrench" in hint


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
