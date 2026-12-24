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
    LiveDialog,
    _agent_desktop,
    _escape_applescript_string,
    _is_assistive_denied,
    _osascript,
    answer_dialog,
    click_button,
    dialog_kind,
    handle_dialogs,
    not_frontmost,
    read_live_dialog,
)
from .live_menu import click_menu
from .live_restart import DEFAULT_APP, _run, default_pgrep, restart_live
from .liveset.media import find_project_root

SAVE_WAIT_SECONDS = 10.0
RESTART_WAIT_SECONDS = 120.0
WINDOW_WAIT_SECONDS = 10.0
NEW_WAIT_SECONDS = 60.0
EXPORT_WAIT_SECONDS = 600.0

_EXPORT_WINDOW = "Export Audio/Video"
_SAVE_WINDOW = "Save"
# A notice naming the save itself is a failed save even when it also matches a harmless notice.
_SAVE_FAILURE_WORDS = ("save", "saving", "disk", "permission", "저장", "디스크", "권한")
_CANCEL_LABELS = ("cancel", "취소")

# `entire contents` must be stored first: iterating it inline silently finds nothing.
_EXPORT_PRESS_SCRIPT = f"""
tell application "System Events" to tell process "{PROCESS_NAME}"
  set els to entire contents of window "{_EXPORT_WINDOW}"
  repeat with e in els
    try
      if (value of attribute "AXIdentifier" of e) is "Base.FinalButtonsBox.ExportButton" then
        perform action "AXPress" of e
        return "pressed"
      end if
    end try
  end repeat
  return ""
end tell
"""

# Go To (cmd+shift+G) takes the folder; its value is set through AX because keystroke drops
# characters. keystroke goes to the frontmost app, so Live is brought forward first.
_SAVE_PANEL_SCRIPT = """
tell application "System Events" to tell process "{process}"
  set frontmost to true
  if not frontmost then return "not_frontmost"
  key code 5 using {{command down, shift down}} -- G key: keystroke fails under a Korean input
  -- Reading AXFocusedUIElement here takes ~24s; the Go To sheet's field answers at once.
  repeat 20 times
    if exists sheet 1 of window "{window}" then exit repeat
    delay 0.1
  end repeat
  if not (exists sheet 1 of window "{window}") then return "no_path_field"
  set f to text field 1 of sheet 1 of window "{window}"
  if (value of attribute "AXIdentifier" of f) is not "PathTextField" then return "no_path_field"
  set value of f to "{folder}"
  if not frontmost then return "not_frontmost"
  key code 36
  delay 0.8
  set value of text field 1 of window "{window}" to "{name}"
  click button "Save" of window "{window}"
  return "saved"
end tell
"""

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
            raise _unreadable_set(error) from error
    try:
        windows = desktop(["list-windows", "--app", PROCESS_NAME])
    except OSError as error:
        raise _unreadable_set(error) from error
    return any(
        unicodedata.normalize("NFC", str(window["title"])) == target.stem for window in windows
    )


def save_set(
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Save the open Set to its own file, as File > Save Live Set does.

    Harmless notices are clicked away; any other dialog means the save is not certain."""
    _require_macos()
    path = _document(osascript)
    if path is None:
        raise _fail(
            "The open Set has never been saved, so it has no file to save to",
            "Save it once in Live (File > Save Live Set As...), then use 'live-set save'.",
        )
    _run_script(osascript, _SAVE_SCRIPT, "Could not save Live's open Set")
    sleep(1.0)
    ui = _ui(osascript)
    settled, dialogs = handle_dialogs(
        # Read again: an unreadable window is no proof that Live saved without a dialog.
        lambda: ui["read"]() is None,
        timeout=SAVE_WAIT_SECONDS,
        sleep=sleep,
        **ui,
    )
    unexpected = [d for d in dialogs if not _is_harmless_notice(d)]
    if unexpected or not settled:
        shown = unexpected or dialogs
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"Live showed a dialog while saving: {'; '.join(d['text'] for d in shown)!r}",
            hint="The Set may not be saved. Check it in Live, then save again.",
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"saved": False, "path": path, "dialogs": dialogs},
        )
    return {"saved": True, "path": path, "dialogs": dialogs}


def _is_harmless_notice(handled: dict[str, Any]) -> bool:
    dialog = LiveDialog(message=handled["text"], buttons=tuple(handled["buttons"]))
    text = dialog.message.lower()
    return dialog_kind(dialog) == "dismiss" and not any(w in text for w in _SAVE_FAILURE_WORDS)


def _ui(osascript: Callable[[str], str]) -> dict[str, Any]:
    return {
        "read": lambda: read_live_dialog(osascript, strict=True),
        "click": lambda label: click_button(label, osascript),
    }


def hide_live(osascript: Callable[[str], str] = _osascript) -> dict[str, Any]:
    """Hide Ableton Live's windows via System Events without quitting."""
    _require_macos()
    outcome = _run_script(osascript, _HIDE_SCRIPT, "Could not hide Ableton Live").strip()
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
    except AppError, OSError:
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


def _run_script(osascript: Callable[[str], str], script: str, action: str) -> str:
    try:
        return osascript(script)
    except (OSError, subprocess.SubprocessError) as error:
        raise _fail(action, f"{error}. Is Live running?") from error


def _document(osascript: Callable[[str], str]) -> str | None:
    try:
        return document_path(osascript)
    except (OSError, subprocess.SubprocessError) as error:
        raise _unreadable_set(error) from error


def _unreadable_set(error: Exception) -> AppError:
    return _fail("Could not read Live's open Set", f"{error}. Is Live running?")


def _window_exists(name: str, osascript: Callable[[str], str]) -> bool:
    script = (
        f'tell application "System Events" to tell process "{PROCESS_NAME}" to return '
        f'exists window "{_escape_applescript_string(name)}"'
    )
    return _run_script(osascript, script, f"Could not read Live's {name} window").strip() == "true"


def _wait_for(
    check: Callable[[], bool], *, timeout: float, sleep: Callable[[float], None], interval: float
) -> bool:
    # Slept time ends it in tests; the wall clock bounds it when osascript or ping block.
    waited, start = 0.0, time.monotonic()
    while True:
        if check():
            return True
        if waited >= timeout or time.monotonic() - start >= timeout:
            return False
        sleep(interval)
        waited += interval


def _wait_window(
    name: str, osascript: Callable[[str], str], sleep: Callable[[float], None]
) -> None:
    if not _wait_for(
        lambda: _window_exists(name, osascript),
        timeout=WINDOW_WAIT_SECONDS,
        sleep=sleep,
        interval=0.5,
    ):
        raise _fail(
            f"Live's {name} window did not open",
            "Check Live's window for a dialog, then retry.",
        )


def new_destination(path: str, suffix: str | None = None) -> Path:
    """The resolved target of a GUI save or export; it must be new, in an existing folder."""
    target = Path(path)
    invalid = ErrorCode.INVALID_ARGUMENT
    _escape_applescript_string(path)  # reject what the save panel cannot take before opening it
    if not target.is_absolute():
        raise _fail(
            f"Destination must be an absolute path: {path}",
            "Pass an absolute --path such as /Users/me/Music/demo.als.",
            invalid,
        )
    if suffix is not None and target.suffix.lower() != suffix:
        raise _fail(f"Destination must end in {suffix}: {path}", f"Pass a {suffix} file.", invalid)
    if not target.parent.is_dir():
        raise _fail(
            f"The folder of {path} does not exist",
            "Create the folder first, or pass a path in an existing one.",
            invalid,
        )
    if target.exists():
        raise _fail(
            f"Destination already exists: {path}",
            "Pass a new file name; Live's save panel would ask to replace it.",
            invalid,
        )
    return target.parent.resolve() / target.name


def _fill_save_panel(target: Path, osascript: Callable[[str], str]) -> None:
    script = _SAVE_PANEL_SCRIPT.format(
        process=PROCESS_NAME,
        window=_SAVE_WINDOW,
        folder=_escape_applescript_string(str(target.parent)),
        name=_escape_applescript_string(target.name),
    )
    outcome = _run_script(osascript, script, "Could not fill Live's Save panel").strip()
    if outcome == "not_frontmost":
        raise not_frontmost()
    if outcome != "saved":
        raise _fail(
            "Live's Save panel did not open its Go To field",
            "Close the Save window in Live, then retry.",
        )


def new_set(
    *,
    ping: Callable[[], bool],
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = NEW_WAIT_SECONDS,
) -> dict[str, Any]:
    """File > New Live Set. Live's "save changes?" dialog is cancelled and reported, never
    answered; done once the open Set is untitled and the Remote Script answers ping."""
    _require_macos()
    click_menu("File", "New Live Set", osascript, desktop)
    sleep(1.0)

    def ready() -> bool:
        try:
            dialog = read_live_dialog(osascript, strict=True)
        except AppError:
            return False  # Live's window is unreadable while it loads
        if dialog is None:
            return _document(osascript) is None and ping()
        if dialog_kind(dialog) != "unsaved":
            return False
        cancel = next((b for b in dialog.buttons if b.lower() in _CANCEL_LABELS), None)
        if cancel is not None:
            click_button(cancel, osascript)
        raise AppError(
            error_code=ErrorCode.CONFIRMATION_REQUIRED,
            message=f"Live asks to save changes before a new Set: {dialog.message!r}",
            hint=(
                "Save the open Set first (ableton-cli live-set save, or song save --path for an "
                "untitled Set) or discard its changes in Live, then retry."
            ),
            exit_code=ExitCode.EXECUTION_FAILED,
            details={
                "dialog": {"text": dialog.message, "buttons": list(dialog.buttons)},
                "clicked": cancel,
            },
        )

    if not _wait_for(ready, timeout=wait_seconds, sleep=sleep, interval=0.5):
        raise AppError(
            error_code=ErrorCode.TIMEOUT,
            message=f"Live did not open a new Set within {wait_seconds:.0f}s",
            hint="Check Live's window for a dialog, then run 'ableton-cli wait-ready'.",
            exit_code=ExitCode.TIMEOUT,
        )
    return {"created": True, "via": "gui"}


def save_set_as(
    path: str,
    *,
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """File > Save Live Set As... to a new .als; the open Set must then be that file."""
    _require_macos()
    target = new_destination(path, ".als")
    # Outside a Live project folder, Live saves into a new "<name> Project" folder.
    in_project = target.parent / f"{target.stem} Project" / target.name
    if in_project.exists() and find_project_root(target) is None:
        raise _fail(
            f"Destination already exists: {in_project}",
            "Pass a new file name; Live's save panel would ask to replace it.",
            ErrorCode.INVALID_ARGUMENT,
        )
    click_menu("File", "Save Live Set As...", osascript, desktop)
    _wait_window(_SAVE_WINDOW, osascript, sleep)
    _fill_save_panel(target, osascript)
    saved: list[Path] = []

    def _saved() -> bool:
        doc = _document(osascript)
        saved[:] = [t for t in (target, in_project) if _matches_target_path(doc, t)]
        return bool(saved)

    if not _wait_for(_saved, timeout=SAVE_WAIT_SECONDS, sleep=sleep, interval=0.5):
        raise _fail(
            f"Live's open Set is {_document(osascript)}, not {target}, after Save Live Set As",
            "Check Live's window for a dialog and where the Set was saved.",
        )
    return {"saved": True, "path": str(saved[0]), "via": "gui"}


def created_files(target: Path, before: set[str]) -> list[str]:
    """Files named like target (same stem, any extensions) that were not in before.

    Names compare as NFC: the file system may hand them back decomposed."""
    name = unicodedata.normalize("NFC", target.name)
    stem_dot = unicodedata.normalize("NFC", f"{target.stem}.")
    files = []
    for entry in target.parent.iterdir():
        entry_name = unicodedata.normalize("NFC", entry.name)
        if (entry_name == name or entry_name.startswith(stem_dot)) and str(entry) not in before:
            files.append(str(entry))
    return sorted(files)


def _size(path: str) -> int:
    try:
        return Path(path).stat().st_size
    except OSError:
        return 0


def _window_gone(name: str, osascript: Callable[[str], str]) -> bool:
    # Live can be slow to answer System Events while it renders: a failed check is "not yet".
    try:
        return not _window_exists(name, osascript)
    except AppError:
        return False


def export_audio(
    path: str,
    *,
    ping: Callable[[], bool],
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = EXPORT_WAIT_SECONDS,
) -> dict[str, Any]:
    """File > Export Audio/Video... with the dialog's current settings, saved as path.
    Reports every new file with path's stem (Encode MP3 adds a sibling .mp3)."""
    _require_macos()
    target = new_destination(path)
    before = set(created_files(target, set()))
    click_menu("File", "Export Audio/Video...", osascript, desktop)
    _wait_window(_EXPORT_WINDOW, osascript, sleep)
    pressed = _run_script(osascript, _EXPORT_PRESS_SCRIPT, "Could not press Live's Export button")
    if pressed.strip() != "pressed":
        raise _fail(
            "Live's Export button was not found in the Export Audio/Video window",
            "Close the Export Audio/Video window in Live, then retry.",
        )
    _wait_window(_SAVE_WINDOW, osascript, sleep)
    _fill_save_panel(target, osascript)
    files: list[str] = []
    sizes: list[list[tuple[str, int]]] = [[]]

    def rendered() -> bool:
        if not (_window_gone(_EXPORT_WINDOW, osascript) and _window_gone(_SAVE_WINDOW, osascript)):
            return False
        files[:] = created_files(target, before)
        now = [(name, _size(name)) for name in files]
        # A size unchanged over one poll, and a Remote Script that answers, mean Live is done.
        stable = bool(now) and now == sizes[0]
        sizes[0] = now
        return stable and ping()

    if not _wait_for(rendered, timeout=wait_seconds, sleep=sleep, interval=1.0):
        raise AppError(
            error_code=ErrorCode.TIMEOUT,
            message=f"Live did not finish exporting {path} within {wait_seconds:.0f}s",
            hint="Check Live's window for the export progress or a dialog.",
            exit_code=ExitCode.TIMEOUT,
            details={"files": files},
        )
    return {"exported": True, "path": path, "files": files, "via": "gui"}


def open_set(
    path: str,
    *,
    unsaved: str = "fail",
    recover: bool | None = False,
    app: str = DEFAULT_APP,
    headless: bool = False,
    run: Callable[[list[str]], None] = _run,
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
    run: Callable[[list[str]], None] = _run,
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
    wait until the Remote Script answers ping. Live is force-killed only with unsaved
    "discard"; the recovery dialog that can follow is answered only with recover."""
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
        target = path or _document(osascript)
    policy: dict[str, Any] = {"recover": recover, "unsaved": unsaved, **_ui(osascript)}

    def quit_dialogs() -> None:
        try:
            answer_dialog(handled, **policy)
        except AppError as error:
            # Live's window goes away while it quits; the grace period bounds the retries.
            if error.error_code == ErrorCode.CONFIRMATION_REQUIRED:
                raise

    restart_kwargs: dict[str, Any] = {
        "app": app,
        "quit_dialogs": quit_dialogs,
        "allow_force_kill": unsaved == "discard",
    }
    if headless:
        restart_kwargs["headless"] = True
    restarted = restart(**restart_kwargs)
    if restarted["force_killed"] and not recover:
        # The kill itself caused the recovery dialog: declining it would discard the user's work.
        policy["recover"] = None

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
            "recover": policy["recover"],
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
