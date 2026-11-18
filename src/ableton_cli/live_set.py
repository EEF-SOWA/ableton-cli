"""Save and open Live Sets through Live's own menus and the `open` command (macOS only).

Live's script API cannot save or open a Set (``song_save_supported`` is false), so these go
through System Events like ``live_dialog``: the terminal needs Accessibility permission.
"""

from __future__ import annotations

import subprocess
import sys
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any
from urllib.parse import unquote, urlparse

from .errors import AppError, ErrorCode, ExitCode
from .live_dialog import PROCESS_NAME, _osascript, click_button, read_live_dialog
from .live_restart import DEFAULT_APP

# Buttons that close Live's "save changes?" dialog without saving.
_DISCARD_LABELS = ("no", "don't save", "아니요", "아니오", "저장 안 함")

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


def _fail(message: str, hint: str, code: ErrorCode = ErrorCode.INVALID_ARGUMENT) -> AppError:
    return AppError(
        error_code=code, message=message, hint=hint, exit_code=ExitCode.EXECUTION_FAILED
    )


def _require_macos() -> None:
    if sys.platform != "darwin":
        raise _fail("live-set needs macOS", "Save or open the Set in Live itself.")


def document_path(osascript: Callable[[str], str] = _osascript) -> str | None:
    """The .als file of Live's main window, or None for a Set that was never saved."""
    for line in osascript(_DOCUMENTS_SCRIPT).splitlines():
        url = line.strip()
        if url:
            return unquote(urlparse(url).path) if url.startswith("file:") else url
    return None


def save_set(
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Save the open Set to its own file, as File > Save Live Set does."""
    _require_macos()
    path = document_path(osascript)
    if path is None:
        raise _fail(
            "The open Set has never been saved, so it has no file to save to",
            "Save it once in Live (File > Save Live Set As...), then use 'live-set save'.",
        )
    osascript(_SAVE_SCRIPT)
    sleep(1.0)
    dialog = read_live_dialog(osascript)
    return {"saved": True, "path": path, "dialog": dialog.to_dict() if dialog else None}


def open_set(
    path: str,
    *,
    discard_changes: bool,
    app: str = DEFAULT_APP,
    run: Callable[[list[str]], None] | None = None,
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = 10.0,
) -> dict[str, Any]:
    """Open an .als in Live. Live asks first when the open Set has unsaved changes: that
    dialog is answered "No" only with discard_changes, otherwise it is left for the user."""
    _require_macos()
    target = Path(path).expanduser().resolve()
    if target.suffix.lower() != ".als" or not target.is_file():
        raise _fail(f"Not a Live Set file: {target}", "Pass an existing .als file.")
    if run is None:

        def run(cmd: list[str]) -> None:
            subprocess.run(cmd, check=True, capture_output=True, timeout=15)

    run(["open", "-a", app, str(target)])
    waited = 0.0
    discarded = False
    while waited < wait_seconds:
        if document_path(osascript) == str(target):
            return {
                "opened": True,
                "path": str(target),
                "discarded_changes": discarded,
                "dialog": None,
            }
        dialog = read_live_dialog(osascript)
        if dialog is not None and not dialog.is_recovery:
            label = next((b for b in dialog.buttons if b.lower() in _DISCARD_LABELS), None)
            if not discard_changes or label is None or discarded:
                return {
                    "opened": False,
                    "path": str(target),
                    "discarded_changes": discarded,
                    "dialog": dialog.to_dict(),
                }
            click_button(label, osascript)
            discarded = True
        sleep(0.5)
        waited += 0.5
    return {"opened": False, "path": str(target), "discarded_changes": discarded, "dialog": None}
