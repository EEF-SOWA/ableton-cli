"""Save and open Live Sets through Live's own menus and the `open` command (macOS only).

Live's script API cannot save or open a Set (``song_save_supported`` is false), so these go
through System Events like ``live_dialog``: the terminal needs Accessibility permission.
"""

from __future__ import annotations

import subprocess
import sys
import time
import unicodedata
from collections.abc import Callable
from pathlib import Path
from typing import Any
from urllib.parse import unquote, urlparse

from .errors import AppError, ErrorCode, ExitCode
from .live_dialog import (
    PROCESS_NAME,
    _agent_desktop,
    _is_assistive_denied,
    _osascript,
    answer_dialog,
    click_button,
    handle_dialogs,
    read_live_dialog,
)
from .live_restart import DEFAULT_APP, default_pgrep, restart_live

SAVE_WAIT_SECONDS = 10.0
RESTART_WAIT_SECONDS = 120.0

_DOCUMENTS_SCRIPT = f"""
tell application "System Events"
  if not (exists process "{PROCESS_NAME}") then return ""
  tell process "{PROCESS_NAME}"
    set out to ""
    repeat with w in windows
      try
        set d to value of attribute "AXDocument" of w
        if d is not missing value then set out to out & d & linefeed
      end try
    end repeat
    return out
  end tell
end tell
"""

_SAVE_SCRIPT = (
    f'tell application "System Events" to tell process "{PROCESS_NAME}" to click '
    'menu item "Save Live Set" of menu 1 of menu bar item "File" of menu bar 1'
)

_HIDE_SCRIPT = f"""
tell application "System Events"
  if not (exists process "{PROCESS_NAME}") then return "not_running"
  set visible of process "{PROCESS_NAME}" to false
  return "hidden"
end tell
"""


def _fail(message: str, hint: str, code: ErrorCode = ErrorCode.INTERNAL_ERROR) -> AppError:
    # Argument errors exit 2; Live-side failures exit 20 like live_restart's.
    invalid = code == ErrorCode.INVALID_ARGUMENT
    exit_code = ExitCode.INVALID_ARGUMENT if invalid else ExitCode.EXECUTION_FAILED
    return AppError(error_code=code, message=message, hint=hint, exit_code=exit_code)


def _require_macos() -> None:
    if sys.platform != "darwin":
        raise _fail(
            "live-set needs macOS", "Save or open the Set in Live itself.", ErrorCode.UNSUPPORTED_OS
        )


def _is_set_file(path: Path) -> bool:
    return path.suffix.lower() == ".als" and path.is_file()


def document_path(osascript: Callable[[str], str] = _osascript) -> str | None:
    """The .als file of Live's main window, or None for a Set that was never saved."""
    for line in osascript(_DOCUMENTS_SCRIPT).splitlines():
        url = line.strip()
        if url:
            path = unquote(urlparse(url).path) if url.startswith("file:") else url
            # Live reports NFD names, typed paths are NFC: Hangul names never matched
            return unicodedata.normalize("NFC", path)
    return None


def _is_open(
    target: Path,
    osascript: Callable[[str], str],
    desktop: Callable[[list[str]], dict[str, Any]],
) -> bool:
    """Whether Live has target open.

    Without the osascript Accessibility grant only the window titles are readable. A title is
    the Set's bare name.
    """
    try:
        return _matches_target_path(document_path(osascript), target)
    except OSError as error:
        if not _is_assistive_denied(error):
            raise
    windows = desktop(["list-windows", "--app", PROCESS_NAME])
    return any(
        unicodedata.normalize("NFC", str(window["title"])) == target.stem for window in windows
    )


def save_set(
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Save the open Set to its own file, as File > Save Live Set does."""
    _require_macos()
    try:
        path = document_path(osascript)
    except OSError as error:
        raise _fail("Could not read Live's open Set", f"{error}. Is Live running?") from error
    if path is None:
        raise _fail(
            "The open Set has never been saved, so it has no file to save to",
            "Save it once in Live (File > Save Live Set As...), then use 'live-set save'.",
        )
    try:
        osascript(_SAVE_SCRIPT)
    except OSError as error:
        raise _fail("Could not save Live's open Set", f"{error}. Is Live running?") from error
    sleep(1.0)
    _, dialogs = handle_dialogs(
        lambda: True, timeout=SAVE_WAIT_SECONDS, sleep=sleep, **_ui(osascript)
    )
    return {"saved": True, "path": path, "dialogs": dialogs}


def _ui(osascript: Callable[[str], str]) -> dict[str, Any]:
    return {
        "read": lambda: read_live_dialog(osascript),
        "click": lambda label: click_button(label, osascript),
    }


def hide_live(osascript: Callable[[str], str] = _osascript) -> dict[str, Any]:
    """Hide Ableton Live's windows via System Events without quitting."""
    _require_macos()
    try:
        outcome = osascript(_HIDE_SCRIPT).strip()
    except OSError as error:
        raise _fail("Could not hide Ableton Live", f"{error}. Is Live running?") from error
    if outcome == "not_running":
        raise _fail(
            "Ableton Live is not running",
            "Start Live first, e.g. 'ableton-cli --headless live-set start'.",
        )
    return {"hidden": True}


def hide_best_effort(osascript: Callable[[str], str] = _osascript) -> bool:
    """Best-effort hide Live after a headless launch or open; never fails the caller."""
    try:
        return osascript(_HIDE_SCRIPT).strip() == "hidden"
    except OSError:
        return False


def _matches_target_path(doc: str | None, target: Path) -> bool:
    if doc is None:
        return False
    if doc == str(target):
        return True
    try:
        return Path(doc).resolve() == target
    except OSError:
        return False


def open_set(
    path: str,
    *,
    unsaved: str = "fail",
    recover: bool = False,
    app: str = DEFAULT_APP,
    headless: bool = False,
    run: Callable[[list[str]], None] | None = None,
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = 60.0,
    handled: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Open an .als in Live. Live's "save changes?" dialog is answered per unsaved
    (save, discard, or fail with an error); other dialogs follow DIALOG_POLICY."""
    _require_macos()
    target = Path(unicodedata.normalize("NFC", path)).expanduser().resolve()
    if not _is_set_file(target):
        raise _fail(
            f"Not a Live Set file: {target}",
            "Pass an existing .als file.",
            ErrorCode.INVALID_ARGUMENT,
        )
    if run is None:

        def run(cmd: list[str]) -> None:
            subprocess.run(cmd, check=True, capture_output=True, timeout=15)

    cmd = (
        ["open", "-g", "-j", "-a", app, str(target)]
        if headless
        else ["open", "-a", app, str(target)]
    )
    run(cmd)
    opened, dialogs = handle_dialogs(
        lambda: _is_open(target, osascript, desktop),
        timeout=wait_seconds,
        recover=recover,
        unsaved=unsaved,
        sleep=sleep,
        handled=handled,
        **_ui(osascript),
    )
    if headless:
        hide_best_effort(osascript)
    return {"opened": opened, "path": str(target), "dialogs": dialogs}


def start_set(
    *,
    ping: Callable[[], bool],
    path: str | None = None,
    unsaved: str = "fail",
    recover: bool = False,
    app: str = DEFAULT_APP,
    headless: bool = False,
    pgrep: Callable[[str], list[int]] = default_pgrep,
    run: Callable[[list[str]], None] | None = None,
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
    open_file: Callable[..., dict[str, Any]] = open_set,
    wait_seconds: float = RESTART_WAIT_SECONDS,
) -> dict[str, Any]:
    """Start Live if needed, answer startup dialogs, optionally open a Set, and wait for ping."""
    _require_macos()
    if path is not None and not _is_set_file(Path(path).expanduser()):
        raise _fail(
            f"Not a Live Set file: {path}",
            "Pass an existing .als file to --path.",
            ErrorCode.INVALID_ARGUMENT,
        )
    if run is None:

        def run(cmd: list[str]) -> None:
            subprocess.run(cmd, check=True, capture_output=True, timeout=15)

    already_running = bool(pgrep(app))
    if not already_running:
        cmd = ["open", "-g", "-j", "-a", app] if headless else ["open", "-a", app]
        run(cmd)

    handled: list[dict[str, Any]] = []
    policy: dict[str, Any] = {"recover": recover, "unsaved": unsaved, **_ui(osascript)}

    def wait_ready() -> None:
        ready, _ = handle_dialogs(
            ping, timeout=wait_seconds, sleep=sleep, handled=handled, **policy
        )
        if not ready:
            raise AppError(
                error_code=ErrorCode.TIMEOUT,
                message=f"Live did not answer ping within {wait_seconds:.0f}s after start",
                hint="Check Live's window for a dialog, then run 'ableton-cli wait-ready'.",
                exit_code=ExitCode.TIMEOUT,
                details={"handled": handled},
            )

    wait_ready()
    hidden = hide_best_effort(osascript) if headless else False
    opened = None
    if path is not None:
        open_kwargs: dict[str, Any] = {
            "unsaved": unsaved,
            "recover": recover,
            "app": app,
            "osascript": osascript,
            "sleep": sleep,
            "wait_seconds": wait_seconds,
            "handled": handled,
        }
        if headless:
            open_kwargs["headless"] = True
        opened = open_file(path, **open_kwargs)["opened"]
        if not opened:
            raise AppError(
                error_code=ErrorCode.TIMEOUT,
                message=f"Live did not finish opening {path} within {wait_seconds:.0f}s",
                hint="Check Live's window for a dialog, then run 'ableton-cli wait-ready'.",
                exit_code=ExitCode.TIMEOUT,
                details={"handled": handled},
            )
        wait_ready()
        if headless:
            hidden = hide_best_effort(osascript) or hidden
    return {
        "app": app,
        "already_running": already_running,
        "headless": headless,
        "hidden": hidden,
        "path": path,
        "opened": opened,
        "ready": True,
        "dialogs": handled,
    }


def restart_set(
    *,
    ping: Callable[[], bool],
    save: bool = False,
    path: str | None = None,
    unsaved: str = "fail",
    recover: bool = False,
    app: str = DEFAULT_APP,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
    restart: Callable[..., dict[str, Any]] = restart_live,
    open_file: Callable[..., dict[str, Any]] = open_set,
    wait_seconds: float = RESTART_WAIT_SECONDS,
) -> dict[str, Any]:
    """Optionally save, quit and relaunch Live answering its dialogs, reopen the Set, and
    wait until the Remote Script answers ping."""
    _require_macos()
    if path is not None and not _is_set_file(Path(path).expanduser()):
        raise _fail(
            f"Not a Live Set file: {path}",
            "Pass an existing .als file to --path.",
            ErrorCode.INVALID_ARGUMENT,
        )
    handled: list[dict[str, Any]] = []
    if save:
        saved = save_set(osascript, sleep)
        handled.extend(saved["dialogs"])
        target = path or saved["path"]
    else:
        try:
            target = path or document_path(osascript)
        except OSError as error:
            raise _fail("Could not read Live's open Set", f"{error}. Is Live running?") from error
    policy: dict[str, Any] = {"recover": recover, "unsaved": unsaved, **_ui(osascript)}
    restart_kwargs: dict[str, Any] = {
        "app": app,
        "quit_dialogs": lambda: answer_dialog(handled, **policy),
    }
    if headless:
        restart_kwargs["headless"] = True
    restarted = restart(**restart_kwargs)

    def wait_ready() -> None:
        ready, _ = handle_dialogs(
            ping, timeout=wait_seconds, sleep=sleep, handled=handled, **policy
        )
        if not ready:
            raise AppError(
                error_code=ErrorCode.TIMEOUT,
                message=f"Live did not answer ping within {wait_seconds:.0f}s after the restart",
                hint="Check Live's window for a dialog, then run 'ableton-cli wait-ready'.",
                exit_code=ExitCode.TIMEOUT,
                details={"handled": handled},
            )

    wait_ready()
    if headless:
        hide_best_effort(osascript)
    opened = None
    if target is not None:
        open_kwargs: dict[str, Any] = {
            "unsaved": unsaved,
            "recover": recover,
            "app": app,
            "osascript": osascript,
            "sleep": sleep,
            # A request held open while the Set loads deadlocks Live: wait for the document first.
            "wait_seconds": wait_seconds,
            "handled": handled,
        }
        if headless:
            open_kwargs["headless"] = True
        opened = open_file(target, **open_kwargs)["opened"]
        if not opened:
            raise AppError(
                error_code=ErrorCode.TIMEOUT,
                message=f"Live did not finish opening {target} within {wait_seconds:.0f}s",
                hint="Check Live's window for a dialog, then run 'ableton-cli wait-ready'.",
                exit_code=ExitCode.TIMEOUT,
                details={"handled": handled},
            )
        wait_ready()
        if headless:
            hide_best_effort(osascript)
    return {
        "app": app,
        "force_killed": restarted["force_killed"],
        "saved": save,
        "path": target,
        "opened": opened,
        "ready": True,
        "dialogs": handled,
    }
