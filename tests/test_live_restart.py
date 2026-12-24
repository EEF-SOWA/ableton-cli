from __future__ import annotations

from ableton_cli.live_restart import app_pids, restart_live

_QUIT_LIVE = [
    "osascript",
    "-e",
    "on run argv",
    "-e",
    "tell application (item 1 of argv) to quit",
    "-e",
    "end run",
    "Live",
]


def test_app_pids_matches_only_the_app_bundle_executable() -> None:
    ps_output = (
        "  101 /Applications/Ableton Live 12 Suite.app/Contents/MacOS/Live\n"
        "  102 /usr/bin/tail\n"
        "  103 /Applications/Ableton Live 12 Suite Beta.app/Contents/MacOS/Live\n"
        "  104 /opt/homebrew/bin/python3\n"
    )
    # tail/python whose arguments mention the app name are not Live; neither is a sibling app.
    assert app_pids("Ableton Live 12 Suite", ps_output) == [101]
    assert app_pids(".", ps_output) == []


def test_restart_live_quits_gracefully_and_relaunches() -> None:
    cmds: list[list[str]] = []
    running = {"live": True}

    def run(cmd: list[str]) -> None:
        if cmd[0] == "osascript":
            running["live"] = False
        cmds.append(cmd)

    result = restart_live(
        app="Live",
        pgrep=lambda _name: [123] if running["live"] else [],
        run=run,
        sleep=lambda _s: None,
        launch=lambda name: cmds.append(["open", "-a", name]),
    )

    assert cmds == [
        _QUIT_LIVE,
        ["open", "-a", "Live"],
    ]
    assert result == {"app": "Live", "grace_seconds": 10.0, "force_killed": False}


def test_restart_live_force_kills_after_grace_period() -> None:
    cmds: list[list[str]] = []

    def run(cmd: list[str]) -> None:
        cmds.append(cmd)

    quit_sent = {"done": False}

    def run_quit_tracker(cmd: list[str]) -> None:
        if cmd[0] == "osascript":
            quit_sent["done"] = True
        cmds.append(cmd)

    def pgrep(_name: str) -> list[int]:
        # Live refuses to quit: it stays visible to pgrep until force-killed.
        return [123]

    result = restart_live(
        app="Live",
        grace_seconds=0.0,
        pgrep=pgrep,
        run=run_quit_tracker,
        sleep=lambda _s: None,
        launch=lambda name: cmds.append(["open", "-a", name]),
    )

    assert ["kill", "-9", "123"] in cmds
    assert result["force_killed"] is True
    assert "crash-recovery" in result["note"]
    assert quit_sent["done"] is True


def test_restart_live_skips_quit_when_live_is_not_running() -> None:
    cmds: list[list[str]] = []

    result = restart_live(
        app="Live",
        pgrep=lambda _name: [],
        run=lambda cmd: cmds.append(cmd),
        sleep=lambda _s: None,
        launch=lambda name: cmds.append(["open", "-a", name]),
    )

    assert cmds == [["open", "-a", "Live"]]
    assert result["force_killed"] is False


def test_restart_live_recovers_after_launch_when_asked() -> None:
    order: list[str] = []

    result = restart_live(
        app="Live",
        pgrep=lambda _name: [],
        run=lambda cmd: None,
        sleep=lambda _s: None,
        launch=lambda name: order.append("launch"),
        recover_dialog=lambda: order.append("recover") or True,
    )

    assert order == ["launch", "recover"]
    assert result["recovered"] is True


def test_restart_live_force_kills_when_the_quit_request_times_out() -> None:
    from ableton_cli.errors import AppError, ErrorCode, ExitCode

    cmds: list[list[str]] = []

    def run(cmd: list[str]) -> None:
        cmds.append(cmd)
        if cmd[0] == "osascript":
            raise AppError(
                error_code=ErrorCode.INTERNAL_ERROR,
                message="timed out",
                hint="",
                exit_code=ExitCode.EXECUTION_FAILED,
            )

    result = restart_live(
        app="Live",
        grace_seconds=0.0,
        pgrep=lambda _name: [123],
        run=run,
        sleep=lambda _s: None,
        launch=lambda name: cmds.append(["open", "-a", name]),
    )

    assert cmds == [
        _QUIT_LIVE,
        ["kill", "-9", "123"],
        ["open", "-a", "Live"],
    ]
    assert result["force_killed"] is True


def test_restart_live_answers_quit_dialogs_during_the_grace_period() -> None:
    running = {"live": True}
    calls: list[str] = []

    def quit_dialogs() -> None:
        calls.append("dialog")
        running["live"] = False  # "save changes?" answered, Live quits

    result = restart_live(
        app="Live",
        pgrep=lambda _name: [123] if running["live"] else [],
        run=lambda cmd: None,
        sleep=lambda _s: None,
        launch=lambda name: calls.append("launch"),
        quit_dialogs=quit_dialogs,
    )

    assert calls == ["dialog", "launch"]
    assert result["force_killed"] is False


def test_restart_live_headless_launches_in_background() -> None:
    cmds: list[list[str]] = []

    result = restart_live(
        app="Live",
        pgrep=lambda _name: [],
        run=cmds.append,
        sleep=lambda _s: None,
        headless=True,
    )

    assert cmds == [["open", "-g", "-j", "-a", "Live"]]
    assert result["force_killed"] is False


def test_restart_live_never_kills_when_force_kill_is_not_allowed() -> None:
    import pytest

    from ableton_cli.errors import AppError, ExitCode

    cmds: list[list[str]] = []
    with pytest.raises(AppError) as exc:
        restart_live(
            app="Live",
            grace_seconds=0.0,
            pgrep=lambda _name: [123],
            run=cmds.append,
            sleep=lambda _s: None,
            allow_force_kill=False,
        )

    assert cmds == [_QUIT_LIVE]
    assert exc.value.error_code == "TIMEOUT"
    assert exc.value.exit_code == ExitCode.TIMEOUT
