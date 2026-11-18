from __future__ import annotations

import pytest

from ableton_cli.live_dialog import (
    LiveDialog,
    click_recover,
    parse_dialog,
    read_live_dialog,
    wait_and_recover,
)

_RECOVERY = (
    "T|Live unexpectedly quit while you were working on the Live Set. Recover your work?\n"
    "B|No\nB|Yes\n"
)


def test_parse_dialog_reads_message_and_buttons() -> None:
    dialog = parse_dialog(_RECOVERY)

    assert dialog is not None
    assert dialog.buttons == ("No", "Yes")
    assert dialog.is_recovery


def test_parse_dialog_without_buttons_is_not_a_dialog() -> None:
    assert parse_dialog("") is None
    assert parse_dialog("T|just text\n") is None


def test_non_recovery_dialog_is_not_recovery() -> None:
    assert not LiveDialog("Save changes?", ("No", "Yes")).is_recovery


def test_click_recover_clicks_yes_only_for_recovery_dialog(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys.platform", "darwin")
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        return _RECOVERY

    assert click_recover(osascript) is True
    assert 'description is "Yes"' in scripts[-1]


def test_click_recover_leaves_other_dialogs_alone(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys.platform", "darwin")
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        return "T|Save changes?\nB|No\nB|Yes\n"

    assert click_recover(osascript) is False
    assert len(scripts) == 1  # read only, no click


def test_read_live_dialog_returns_none_when_osascript_fails() -> None:
    def osascript(_script: str) -> str:
        raise OSError("not allowed assistive access")

    assert read_live_dialog(osascript) is None


def test_wait_and_recover_polls_until_the_dialog_appears() -> None:
    answers = iter([False, False, True])
    sleeps: list[float] = []

    assert wait_and_recover(10, click=lambda: next(answers), sleep=sleeps.append) is True
    assert len(sleeps) == 2


def test_wait_and_recover_gives_up_after_the_wait() -> None:
    assert wait_and_recover(2, click=lambda: False, sleep=lambda _s: None) is False


def test_read_live_dialog_skips_osascript_off_macos(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys.platform", "linux")

    def osascript(_script: str) -> str:
        raise AssertionError("osascript must not run off macOS")

    assert read_live_dialog(osascript) is None
    assert click_recover(osascript) is False


def test_click_recover_can_decline_and_close_single_button_dialogs(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys.platform", "darwin")
    scripts: list[str] = []
    shown = [_RECOVERY]

    def osascript(script: str) -> str:
        scripts.append(script)
        return shown[0]

    assert click_recover(osascript, recover=False) is True
    assert 'description is "No"' in scripts[-1]

    shown[0] = "T|Audio is disabled.\nB|OK\n"
    assert click_recover(osascript) is False
    assert click_recover(osascript, dismiss_ok=True) is True
    assert 'description is "OK"' in scripts[-1]

    shown[0] = "T|Save changes?\nB|No\nB|Yes\n"
    assert click_recover(osascript, dismiss_ok=True) is False


def test_wait_and_recover_keeps_polling_for_a_follow_up_dialog() -> None:
    answers = iter([False, True, False, True, False, False])
    sleeps: list[float] = []

    assert (
        wait_and_recover(10, click=lambda: next(answers), sleep=sleeps.append, follow_up=2) is True
    )
    assert len(sleeps) == 5  # second click at 3 s extends the wait to 5 s


def test_wait_and_recover_stops_clicking_after_max_clicks() -> None:
    clicks: list[bool] = []

    def click() -> bool:
        clicks.append(True)
        return True

    assert wait_and_recover(0, click=click, sleep=lambda _s: None, follow_up=2) is True
    assert len(clicks) == 3
