"""Detect and answer the modal dialog that blocks Ableton Live's startup (macOS only).

A force-killed Live asks "recover your work?" on the next launch and loads nothing
(no Remote Script, no port) until the dialog is answered. The dialog is read and
clicked through System Events, so the terminal needs Accessibility permission.
Only the recovery dialog is answered automatically, plus a single-button dialog when
dismissing is explicitly allowed; any other dialog is just reported.
"""

from __future__ import annotations

import subprocess
import sys
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

PROCESS_NAME = "Live"
_RECOVER_MESSAGE_WORDS = ("recover", "복구")
_RECOVER_BUTTON_LABELS = ("yes", "recover", "예", "복구")

# shortcut: reads only window 1 / group 1 (where Live puts its modal text and buttons),
# upgrade to a recursive walk if Live moves them.
_READ_SCRIPT = f"""
tell application "System Events"
  if not (exists process "{PROCESS_NAME}") then return ""
  tell process "{PROCESS_NAME}"
    if (count of windows) is 0 then return ""
    set g to missing value
    try
      set g to group 1 of window 1
    end try
    if g is missing value then return ""
    set out to ""
    repeat with t in (every static text of g)
      set out to out & "T|" & (value of t as text) & linefeed
    end repeat
    repeat with b in (every button of g)
      set label to description of b
      if label is missing value then set label to title of b
      if label is missing value then set label to name of b
      set out to out & "B|" & (label as text) & linefeed
    end repeat
    return out
  end tell
end tell
"""


@dataclass(frozen=True)
class LiveDialog:
    message: str
    buttons: tuple[str, ...]

    @property
    def is_recovery(self) -> bool:
        return any(w in self.message.lower() for w in _RECOVER_MESSAGE_WORDS) and any(
            b.lower() in _RECOVER_BUTTON_LABELS for b in self.buttons
        )

    def to_dict(self) -> dict[str, Any]:
        return {
            "message": self.message,
            "buttons": list(self.buttons),
            "recovery": self.is_recovery,
        }


def _osascript(script: str) -> str:
    result = subprocess.run(
        ["osascript", "-e", script], capture_output=True, text=True, timeout=15, check=False
    )
    if result.returncode != 0:
        raise OSError(result.stderr.strip() or "osascript failed")
    return result.stdout


def parse_dialog(output: str) -> LiveDialog | None:
    messages: list[str] = []
    buttons: list[str] = []
    for line in output.splitlines():
        kind, _, text = line.partition("|")
        if kind == "T" and text not in messages:
            messages.append(text)
        elif kind == "B" and text:
            buttons.append(text)
    if not buttons:
        return None
    return LiveDialog(message=" ".join(messages), buttons=tuple(buttons))


def read_live_dialog(osascript: Callable[[str], str] = _osascript) -> LiveDialog | None:
    """Return the blocking dialog, or None when there is none or it cannot be read."""
    if sys.platform != "darwin":
        return None
    try:
        return parse_dialog(osascript(_READ_SCRIPT))
    except OSError, subprocess.SubprocessError:
        return None


def click_recover(
    osascript: Callable[[str], str] = _osascript,
    *,
    recover: bool = True,
    dismiss_ok: bool = False,
) -> bool:
    """Answer Live's recovery dialog (Recover, or the other button when recover is False).

    With dismiss_ok, a dialog with a single button ("Audio is disabled") is closed too.
    False when no such dialog is showing; dialogs with a real choice are left alone.
    """
    dialog = read_live_dialog(osascript)
    if dialog is None:
        return False
    if dialog.is_recovery:
        wanted = [b for b in dialog.buttons if (b.lower() in _RECOVER_BUTTON_LABELS) == recover]
        if not wanted:
            return False
        label = wanted[0]
    elif dismiss_ok and len(dialog.buttons) == 1:
        label = dialog.buttons[0]
    else:
        return False
    click_button(label, osascript)
    return True


def click_button(label: str, osascript: Callable[[str], str] = _osascript) -> None:
    """Click a button of the dialog that read_live_dialog reads."""
    osascript(
        f'tell application "System Events" to tell process "{PROCESS_NAME}" to click '
        f'(first button of group 1 of window 1 whose description is "{label}")'
    )


def wait_and_recover(
    wait_seconds: float,
    *,
    click: Callable[[], bool] = click_recover,
    sleep: Callable[[float], None] = time.sleep,
    interval: float = 1.0,
    follow_up: float = 0.0,
    max_clicks: int = 3,
) -> bool:
    """Poll for the dialog (it appears seconds after launch) and answer it.

    After an answer, keeps polling for follow_up more seconds: a second dialog can follow.
    Stops answering after max_clicks so a dialog that never closes cannot loop forever.
    """
    waited = 0.0
    clicks = 0
    while True:
        if clicks < max_clicks and click():
            clicks += 1
            wait_seconds = waited + follow_up
        if waited >= wait_seconds:
            return clicks > 0
        sleep(interval)
        waited += interval
