"""Restart Ableton Live so an updated Remote Script takes effect.

Live loads Remote Scripts at launch, so installing a new version while Live runs
does nothing until a restart. Live is asked to quit normally first; only when it
is still running after the grace period is it force-killed. A quit request that fails or
times out (Live is stuck on a dialog) counts as ignored. A force-kill can
trigger Live's session-recovery dialog on the next launch, so callers must opt in.
"""

from __future__ import annotations

import subprocess
import time
from collections.abc import Callable
from typing import Any

from .errors import AppError, ErrorCode, ExitCode

DEFAULT_APP = "Ableton Live 12 Suite"
DEFAULT_GRACE_SECONDS = 10.0


def _run(cmd: list[str]) -> None:
    try:
        subprocess.run(cmd, check=True, capture_output=True, timeout=15)
    except (OSError, subprocess.SubprocessError) as exc:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"command {cmd[0]!r} failed: {exc}",
            hint="Check that Live is installed and the app name matches --app.",
            exit_code=ExitCode.EXECUTION_FAILED,
        ) from exc


def _quit(app: str, pgrep: Callable[[str], list[int]], run: Callable[[list[str]], None]) -> None:
    if not pgrep(app):
        return
    try:
        # The name goes in as an argument, never into the script text.
        run(
            [
                "osascript",
                "-e",
                "on run argv",
                "-e",
                "tell application (item 1 of argv) to quit",
                "-e",
                "end run",
                app,
            ]
        )
    except AppError:
        # Live blocked on a dialog (Settings, save prompt) times the quit out; treat it as
        # "Live ignored the quit" and let the grace period and force-kill take over.
        pass


def _force_kill(pids: list[int], run: Callable[[list[str]], None]) -> None:
    for pid in pids:
        run(["kill", "-9", str(pid)])


def app_pids(app: str, ps_output: str) -> list[int]:
    """PIDs whose executable lives inside <app>.app; a plain substring, not a regex."""
    marker = f"/{app}.app/Contents/MacOS/"
    pids = []
    for line in ps_output.splitlines():
        pid, _, comm = line.strip().partition(" ")
        if pid.isdigit() and marker in comm:
            pids.append(int(pid))
    return pids


def default_pgrep(app: str) -> list[int]:
    # Not `pgrep -f`: that regex matches any command line mentioning the name,
    # and every match is force-killed.
    result = subprocess.run(
        ["ps", "-axo", "pid=,comm="],
        capture_output=True,
        text=True,
        timeout=10,
    )
    return app_pids(app, result.stdout)


def is_app_running(app: str = DEFAULT_APP) -> bool:
    return bool(default_pgrep(app))


def restart_live(
    *,
    app: str = DEFAULT_APP,
    grace_seconds: float = DEFAULT_GRACE_SECONDS,
    pgrep: Callable[[str], list[int]] | None = None,
    run: Callable[[list[str]], None] = _run,
    sleep: Callable[[float], None] = time.sleep,
    launch: Callable[[str], None] | None = None,
    recover_dialog: Callable[[], bool] | None = None,
    quit_dialogs: Callable[[], object] | None = None,
    headless: bool = False,
) -> dict[str, Any]:
    """Quit Live, wait up to the grace period, force-kill stragglers, and relaunch."""
    if pgrep is None:
        pgrep = default_pgrep

    if launch is None:

        def launch(name: str) -> None:
            cmd = ["open", "-g", "-j", "-a", name] if headless else ["open", "-a", name]
            run(cmd)

    _quit(app, pgrep, run)
    deadline = time.monotonic() + grace_seconds
    while pgrep(app) and time.monotonic() < deadline:
        if quit_dialogs is not None:
            # A dialog answered here (save changes?) lets Live quit instead of being force-killed.
            quit_dialogs()
        sleep(0.5)
    pids = pgrep(app)
    forced = bool(pids)
    if pids:
        _force_kill(pids, run)
        sleep(1.0)
    launch(app)
    result: dict[str, Any] = {"app": app, "grace_seconds": grace_seconds, "force_killed": forced}
    if forced:
        result["note"] = (
            "Live ignored the quit and was force-killed; it may show a crash-recovery dialog."
        )
    if recover_dialog is not None:
        # A force-kill makes Live ask to recover; answer it or Live never loads the Remote Script.
        result["recovered"] = recover_dialog()
    return result
