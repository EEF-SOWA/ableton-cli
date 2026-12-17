from __future__ import annotations

from types import SimpleNamespace

import pytest

from ableton_cli.errors import AppError
from ableton_cli.live_dialog import (
    LiveDialog,
    choose_button,
    click_recover,
    handle_dialogs,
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
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="darwin"))
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        return _RECOVERY

    assert click_recover(osascript) is True
    assert 'description is "Yes"' in scripts[-1]


def test_click_recover_leaves_other_dialogs_alone(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="darwin"))
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        return "T|Save changes?\nB|No\nB|Yes\n"

    assert click_recover(osascript) is False
    assert len(scripts) == 1  # read only, no click


def test_read_live_dialog_returns_none_when_osascript_fails() -> None:
    def osascript(_script: str) -> str:
        raise OSError("not allowed assistive access")

    def desktop(_args: list[str]) -> dict[str, object]:
        raise OSError("agent-desktop unavailable")

    # The stub keeps the agent-desktop fallback off the real screen.
    assert read_live_dialog(osascript, desktop) is None


def test_wait_and_recover_polls_until_the_dialog_appears() -> None:
    answers = iter([False, False, True])
    sleeps: list[float] = []

    assert wait_and_recover(10, click=lambda: next(answers), sleep=sleeps.append) is True
    assert len(sleeps) == 2


def test_wait_and_recover_gives_up_after_the_wait() -> None:
    assert wait_and_recover(2, click=lambda: False, sleep=lambda _s: None) is False


def test_read_live_dialog_skips_osascript_off_macos(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="linux"))

    def osascript(_script: str) -> str:
        raise AssertionError("osascript must not run off macOS")

    assert read_live_dialog(osascript) is None
    assert click_recover(osascript) is False


def test_click_recover_can_decline_and_close_single_button_dialogs(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="darwin"))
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


@pytest.mark.parametrize(
    ("dialog", "recover", "unsaved", "expected"),
    [
        (LiveDialog("Audio is disabled.", ("OK",)), False, "fail", "OK"),
        (LiveDialog("Something new happened.", ("Close",)), False, "fail", "Close"),
        (
            LiveDialog("LIVE UNEXPECTEDLY QUIT. Recover your work?", ("No", "Yes")),
            False,
            "fail",
            "No",
        ),
        (
            LiveDialog("Live unexpectedly quit. Recover your work?", ("No", "Yes")),
            True,
            "fail",
            "Yes",
        ),
        (LiveDialog("작업을 복구하시겠습니까?", ("아니요", "예")), False, "fail", "아니요"),
        (
            LiveDialog("Save changes to 'Idea' before closing?", ("Yes", "No", "Cancel")),
            False,
            "fail",
            None,
        ),
        (
            LiveDialog("Save changes to 'Recovered Vocals'?", ("Yes", "No", "Cancel")),
            False,
            "fail",
            None,
        ),
        (LiveDialog("Save changes to 'Idea'?", ("Yes", "No", "Cancel")), False, "save", "Yes"),
        (LiveDialog("Save changes to 'Idea'?", ("Yes", "No", "Cancel")), False, "discard", "No"),
        (
            LiveDialog("변경 사항을 저장하시겠습니까?", ("예", "아니요", "취소")),
            False,
            "discard",
            "아니요",
        ),
        (
            LiveDialog("The plug-in 'Serum' could not be loaded.", ("Skip", "Retry")),
            False,
            "fail",
            "Skip",
        ),
        (LiveDialog("Some media files are missing.", ("Locate", "OK")), False, "fail", "OK"),
        (
            LiveDialog("The audio device sample rate changed.", ("Retry", "Quit")),
            False,
            "fail",
            None,
        ),
        (LiveDialog("Replace the existing file?", ("Replace", "Cancel")), False, "fail", None),
    ],
)
def test_choose_button_follows_the_policy_table(
    dialog: LiveDialog, recover: bool, unsaved: str, expected: str | None
) -> None:
    assert choose_button(dialog, recover=recover, unsaved=unsaved) == expected


def test_handle_dialogs_clicks_until_none_remains_and_records_them() -> None:
    shown = [
        LiveDialog("Audio is disabled.", ("OK",)),
        None,
        LiveDialog("The plug-in 'Serum' could not be loaded.", ("Skip",)),
        None,
    ]
    clicks: list[str] = []
    ready = iter([False, True])

    done, handled = handle_dialogs(
        lambda: next(ready),
        timeout=10,
        read=lambda: shown.pop(0),
        click=clicks.append,
        sleep=lambda _s: None,
    )

    assert done is True
    assert clicks == ["OK", "Skip"]
    assert handled == [
        {"text": "Audio is disabled.", "buttons": ["OK"], "clicked": "OK"},
        {
            "text": "The plug-in 'Serum' could not be loaded.",
            "buttons": ["Skip"],
            "clicked": "Skip",
        },
    ]


def test_handle_dialogs_times_out_without_reaching_done() -> None:
    now = [0.0]

    def sleep(seconds: float) -> None:
        now[0] += seconds

    done, handled = handle_dialogs(
        lambda: False,
        timeout=1,
        read=lambda: None,
        click=lambda _l: None,
        sleep=sleep,
        clock=lambda: now[0],
    )
    assert (done, handled) == (False, [])


def test_handle_dialogs_counts_time_spent_in_done_toward_the_timeout() -> None:
    now = [0.0]
    calls: list[float] = []

    def slow_done() -> bool:
        calls.append(now[0])
        now[0] += 50.0  # a ping that blocks for 50 s
        return False

    done, _handled = handle_dialogs(
        slow_done,
        timeout=120,
        read=lambda: None,
        click=lambda _l: None,
        sleep=lambda _s: None,
        clock=lambda: now[0],
    )

    assert done is False
    assert len(calls) == 3
    assert now[0] <= 120 + 50.0


def test_handle_dialogs_raises_on_an_unknown_dialog_without_clicking() -> None:
    shown = [
        LiveDialog("Audio is disabled.", ("OK",)),
        LiveDialog("Replace?", ("Replace", "Cancel")),
    ]
    clicks: list[str] = []

    with pytest.raises(AppError) as exc:
        handle_dialogs(
            lambda: True,
            timeout=10,
            read=lambda: shown.pop(0),
            click=clicks.append,
            sleep=lambda _s: None,
        )

    assert clicks == ["OK"]
    assert "Replace?" in exc.value.message
    assert exc.value.details["dialog"] == {"text": "Replace?", "buttons": ["Replace", "Cancel"]}
    assert [d["clicked"] for d in exc.value.details["handled"]] == ["OK"]


def test_handle_dialogs_names_the_unsaved_option_when_it_must_fail() -> None:
    with pytest.raises(AppError) as exc:
        handle_dialogs(
            lambda: True,
            timeout=10,
            read=lambda: LiveDialog("Save changes?", ("Yes", "No")),
            click=lambda _l: None,
            sleep=lambda _s: None,
        )
    assert exc.value.error_code == "CONFIRMATION_REQUIRED"
    assert "--unsaved" in exc.value.hint


def test_discard_presses_lives_typographic_dont_save() -> None:
    dialog = LiveDialog(
        message='Save changes to "Idea" before closing?', buttons=("Don’t Save", "Cancel", "Save")
    )
    assert choose_button(dialog, recover=False, unsaved="discard") == "Don’t Save"
    assert choose_button(dialog, recover=False, unsaved="save") == "Save"


def test_click_button_escapes_applescript_quotes_and_backslashes() -> None:
    from ableton_cli.live_dialog import click_button

    scripts: list[str] = []
    click_button('Save "A" \\ Now', scripts.append)

    assert 'whose description is "Save \\"A\\" \\\\ Now"' in scripts[0]
