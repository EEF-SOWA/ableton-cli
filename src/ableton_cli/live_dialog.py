"""Detect and answer the modal dialog that blocks Ableton Live's startup (macOS only).

A force-killed Live asks "recover your work?" on the next launch and loads nothing
(no Remote Script, no port) until the dialog is answered. The dialog is read and
clicked through System Events, so the terminal needs Accessibility permission.
Only the recovery dialog is answered automatically, plus a single-button dialog when
dismissing is explicitly allowed; any other dialog is just reported. live-set open/save/restart
answer dialogs through DIALOG_POLICY instead.
"""

from __future__ import annotations

import json
import subprocess
import sys
import time
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from typing import Any

from .errors import AppError, ErrorCode, ExitCode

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


def _failed(message: str, hint: str, code: ErrorCode = ErrorCode.INTERNAL_ERROR) -> AppError:
    exit_codes = {
        ErrorCode.CONFIG_INVALID: ExitCode.CONFIG_INVALID,
        ErrorCode.INVALID_ARGUMENT: ExitCode.INVALID_ARGUMENT,
        ErrorCode.TIMEOUT: ExitCode.TIMEOUT,
    }
    return AppError(
        error_code=code,
        message=message,
        hint=hint,
        exit_code=exit_codes.get(code, ExitCode.EXECUTION_FAILED),
    )


def run_helper(cmd: list[str], *, timeout: float) -> subprocess.CompletedProcess[str]:
    """Run a system helper; a missing, stuck or unrunnable one is an AppError.

    The exit status is left to the caller.
    """
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, check=False)
    except FileNotFoundError as error:
        raise _failed(
            f"{cmd[0]!r} was not found",
            f"Install {cmd[0]} or put it on PATH, then retry.",
            ErrorCode.CONFIG_INVALID,
        ) from error
    except subprocess.TimeoutExpired as error:
        raise _failed(
            f"{cmd[0]!r} did not finish within {timeout:g}s",
            "Live may still be working or waiting on a dialog. Check its window, then retry.",
            ErrorCode.TIMEOUT,
        ) from error
    except (OSError, subprocess.SubprocessError) as error:
        raise _failed(f"{cmd[0]!r} could not run: {error}", "Check the helper's setup.") from error


def _osascript(script: str, *, timeout: float = 15) -> str:
    """Run a script; a script error raises OSError so callers can spot a missing AX grant."""
    result = run_helper(["osascript", "-e", script], timeout=timeout)
    if result.returncode != 0:
        raise OSError(result.stderr.strip() or "osascript failed")
    return result.stdout


def _is_assistive_denied(error: OSError) -> bool:
    """True when the terminal lacks the Accessibility grant that System Events needs."""
    return "assistive access" in str(error)


def _agent_desktop(args: list[str]) -> dict[str, Any]:
    """Run agent-desktop and return its envelope's data; a failure raises OSError."""
    result = run_helper(["agent-desktop", *args], timeout=30)
    try:
        envelope = json.loads(result.stdout)
    except ValueError as error:
        raise OSError(result.stderr.strip() or "agent-desktop printed no JSON") from error
    if not envelope.get("ok"):
        failure = envelope.get("error") or {}
        raise OSError(f"{failure.get('code')}: {failure.get('message')}")
    return envelope["data"]


# Surfaces where Live's blocking dialog can show up in the accessibility tree, tried in order.
_AX_DIALOG_SURFACES = ("alert", "sheet")


def snapshot_tree(surface: str, desktop: Callable[[list[str]], dict[str, Any]]) -> dict[str, Any]:
    return desktop(["snapshot", "--app", PROCESS_NAME, "--surface", surface, "--compact"])["tree"]


def _walk(node: dict[str, Any]) -> Iterator[dict[str, Any]]:
    yield node
    for child in node.get("children", []):
        yield from _walk(child)


def _role(node: dict[str, Any]) -> str:
    return str(node.get("role", "")).lower().replace(" ", "").replace("-", "")


def find_ref(tree: dict[str, Any], name: str, role: str | None = None) -> str | None:
    """Ref of the first named node (with this role, when given) in an accessibility tree."""
    for node in _walk(tree):
        if node.get("name") == name and node.get("ref_id") and role in (None, _role(node)):
            return node["ref_id"]
    return None


def parse_accessibility_dialog(tree: dict[str, Any]) -> LiveDialog | None:
    messages: list[str] = []
    buttons: list[str] = []
    for node in _walk(tree):
        text = str(node.get("name") or node.get("value") or "")
        if _role(node) == "statictext" and text and text not in messages:
            messages.append(text)
        elif _role(node) == "button" and text:
            buttons.append(text)
    if not buttons:
        return None
    return LiveDialog(message=" ".join(messages), buttons=tuple(buttons))


def _read_dialog_accessibility(desktop: Callable[[list[str]], dict[str, Any]]) -> LiveDialog | None:
    for surface in _AX_DIALOG_SURFACES:
        try:
            dialog = parse_accessibility_dialog(snapshot_tree(surface, desktop))
        except OSError:
            continue
        if dialog is not None:
            return dialog
    return None


def _click_button_accessibility(label: str, desktop: Callable[[list[str]], dict[str, Any]]) -> None:
    for surface in _AX_DIALOG_SURFACES:
        try:
            ref = find_ref(snapshot_tree(surface, desktop), label, role="button")
        except OSError:
            continue
        if ref is not None:
            desktop(["click", ref])
            return
    raise OSError(f"Live dialog button {label!r} not found through Accessibility")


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


def read_live_dialog(
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
    *,
    strict: bool = False,
) -> LiveDialog | None:
    """Return the blocking dialog, or None when there is none.

    Without the osascript Accessibility grant, the dialog is read through agent-desktop.
    When Live's window cannot be read, strict raises; otherwise (doctor) the answer is None.
    """
    if sys.platform != "darwin":
        return None
    try:
        try:
            return parse_dialog(osascript(_READ_SCRIPT))
        except OSError as error:
            if not _is_assistive_denied(error):
                raise
        return _read_dialog_accessibility(desktop)
    except AppError:
        if strict:
            raise
    except (OSError, subprocess.SubprocessError) as error:
        if strict:
            raise _failed(
                f"Could not read Live's window: {error}",
                "Check that Live is running and the terminal has Accessibility permission.",
            ) from error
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
    dialog = read_live_dialog(osascript, strict=True)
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


def _escape_applescript_string(value: str) -> str:
    if "\n" in value or "\r" in value:
        raise _failed(
            f"Text for Live's window must not contain line breaks: {value!r}",
            "Use a name or path on one line.",
            ErrorCode.INVALID_ARGUMENT,
        )
    return value.replace("\\", "\\\\").replace('"', '\\"')


def click_button(
    label: str,
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
) -> None:
    """Click a button of the dialog that read_live_dialog reads."""
    escaped = _escape_applescript_string(label)
    try:
        osascript(
            f'tell application "System Events" to tell process "{PROCESS_NAME}" to click '
            f'(first button of group 1 of window 1 whose description is "{escaped}")'
        )
        return
    except OSError as error:
        if not _is_assistive_denied(error):
            raise _click_failed(label, error) from error
    try:
        _click_button_accessibility(label, desktop)
    except OSError as error:
        raise _click_failed(label, error) from error


def _click_failed(label: str, error: OSError) -> AppError:
    return _failed(
        f"Could not click {label!r} in Live's dialog: {error}", "Answer the dialog in Live."
    )


def require_frontmost(osascript: Callable[[str], str] = _osascript) -> None:
    """Fail unless Live has the keyboard: posted keys go to whichever app is in front."""
    script = f'tell application "System Events" to return frontmost of process "{PROCESS_NAME}"'
    try:
        front = osascript(script).strip() == "true"
    except OSError as error:
        raise _failed(
            f"Could not check that Live is in front: {error}",
            "Check that Live is running, then retry.",
        ) from error
    if not front:
        raise not_frontmost()


def not_frontmost() -> AppError:
    return _failed(
        "Live is not the frontmost app, so no more keys were sent",
        "Leave Live in front until the command ends, then retry.",
    )


# Dialog policy for open/save/restart. Matched case-insensitively on the dialog text; the first
# rule with a matching word wins. A dialog no rule matches is clicked only when it has one button.
# "unsaved" comes first: its message carries the Set name, which may itself contain "recover".
DIALOG_POLICY: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("unsaved", ("save changes", "변경 사항을 저장", "변경사항을 저장")),
    ("recovery", _RECOVER_MESSAGE_WORDS),
    (
        "dismiss",
        (
            "could not be found",
            "could not be loaded",
            "missing",
            "audio device",
            "audio is disabled",
            "sample rate",
            "찾을 수 없",
            "불러올 수 없",
            "로드할 수 없",
            "오디오 장치",
            "샘플 레이트",
            "샘플레이트",
        ),
    ),
)
# Buttons per answer; matched case-insensitively against the full button label.
DIALOG_BUTTONS: dict[str, tuple[str, ...]] = {
    "recover": _RECOVER_BUTTON_LABELS,
    "save": ("yes", "save", "예", "저장"),
    # Live's own label uses a typographic apostrophe.
    "discard": ("no", "don't save", "don’t save", "아니요", "아니오", "저장 안 함"),
    "dismiss": ("ok", "close", "skip", "확인", "닫기", "건너뛰기"),
}
UNSAVED_CHOICES = ("save", "discard", "fail")


def dialog_kind(dialog: LiveDialog) -> str | None:
    text = dialog.message.lower()
    kind = next((kind for kind, words in DIALOG_POLICY if any(w in text for w in words)), None)
    if kind == "recovery" and not dialog.is_recovery:
        return None
    return kind


def choose_button(dialog: LiveDialog, *, recover: bool | None, unsaved: str) -> str | None:
    """The button the policy presses, or None when the dialog needs a human.

    recover None leaves the crash-recovery dialog to the human.
    """
    kind = dialog_kind(dialog)
    if kind == "recovery" and recover is None:
        wanted = []
    elif kind == "recovery":
        wanted = [b for b in dialog.buttons if (b.lower() in DIALOG_BUTTONS["recover"]) == recover]
    elif kind == "unsaved":
        wanted = (
            []
            if unsaved == "fail"
            else [b for b in dialog.buttons if b.lower() in DIALOG_BUTTONS[unsaved]]
        )
    elif kind == "dismiss":
        wanted = [b for b in dialog.buttons if b.lower() in DIALOG_BUTTONS["dismiss"]]
    else:
        wanted = list(dialog.buttons) if len(dialog.buttons) == 1 else []
    return wanted[0] if wanted else None


def answer_dialog(
    handled: list[dict[str, Any]],
    *,
    recover: bool | None = False,
    unsaved: str = "fail",
    read: Callable[[], LiveDialog | None] = read_live_dialog,
    click: Callable[[str], None] = click_button,
) -> bool:
    """Press the policy's button on the showing dialog and record it in handled.

    False when no dialog shows. A dialog the policy leaves to a human raises, naming it.
    """
    dialog = read()
    if dialog is None:
        return False
    label = choose_button(dialog, recover=recover, unsaved=unsaved)
    if label is None:
        unsaved_prompt = dialog_kind(dialog) == "unsaved"
        raise AppError(
            error_code=ErrorCode.CONFIRMATION_REQUIRED,
            message=(
                f"Live asks to save changes: {dialog.message!r} {list(dialog.buttons)}"
                if unsaved_prompt
                else f"Live shows a dialog with no automatic answer: "
                f"{dialog.message!r} {list(dialog.buttons)}"
            ),
            hint=(
                "Pass --unsaved save or --unsaved discard, or answer it in Live."
                if unsaved_prompt
                else "Answer the dialog in Live, then retry."
            ),
            exit_code=ExitCode.EXECUTION_FAILED,
            details={
                "dialog": {"text": dialog.message, "buttons": list(dialog.buttons)},
                "handled": handled,
            },
        )
    entry = {"text": dialog.message, "buttons": list(dialog.buttons), "clicked": label}
    if handled and handled[-1] == {**entry, "click_error": handled[-1].get("click_error")}:
        handled.pop()  # the same dialog again after a failed click
    # Recorded first: a click can fail after it closed the dialog.
    handled.append(entry)
    try:
        click(label)
    except AppError as error:
        entry["click_error"] = error.message
        raise
    return True


def handle_dialogs(
    done: Callable[[], bool],
    *,
    timeout: float,
    recover: bool | None = False,
    unsaved: str = "fail",
    read: Callable[[], LiveDialog | None] = read_live_dialog,
    click: Callable[[str], None] = click_button,
    sleep: Callable[[float], None] = time.sleep,
    interval: float = 0.5,
    handled: list[dict[str, Any]] | None = None,
    clock: Callable[[], float] = time.monotonic,
) -> tuple[bool, list[dict[str, Any]]]:
    """Answer dialogs until none shows and done() holds, or until timeout seconds pass.

    Returns whether done() was reached and every dialog handled so far. Live's window can be
    unreadable for a while as it starts or loads, so that is an error only at the timeout.
    """
    handled = [] if handled is None else handled
    # A wall-clock deadline: read() and done() can each block for seconds.
    deadline = clock() + timeout
    while True:
        failure: AppError | None = None
        answered = False
        try:
            answered = answer_dialog(
                handled, recover=recover, unsaved=unsaved, read=read, click=click
            )
        except AppError as error:
            if error.error_code == ErrorCode.CONFIRMATION_REQUIRED:
                raise
            failure = error
        try:
            if not answered and done():
                return True, handled
        except AppError as error:
            if error.error_code == ErrorCode.CONFIG_INVALID:
                raise
            failure = error
        if clock() >= deadline:
            if failure is not None:
                raise failure
            return False, handled
        sleep(interval)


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
    Best effort: a dialog that cannot be read or clicked counts as not answered.
    """

    def _clicked() -> bool:
        try:
            return click()
        except AppError:
            return False

    waited = 0.0
    clicks = 0
    while True:
        if clicks < max_clicks and _clicked():
            clicks += 1
            wait_seconds = waited + follow_up
        if waited >= wait_seconds:
            return clicks > 0
        sleep(interval)
        waited += interval
