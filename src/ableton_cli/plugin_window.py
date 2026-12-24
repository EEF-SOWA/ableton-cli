"""Open or close a device's plug-in window.

``toggle`` uses Live's Command+Option+P shortcut, which only shows or hides a window
Live already made. ``open`` makes it the first time: it shows the device in Detail
View and presses the device title bar's wrench through the accessibility tree.
"""

from __future__ import annotations

import ctypes
import subprocess
import sys
import time
from collections.abc import Callable
from typing import Any

from .errors import AppError, ErrorCode, ExitCode
from .live_dialog import PROCESS_NAME, require_frontmost
from .live_restart import DEFAULT_APP
from .screenshot import WindowInfo, list_onscreen_windows

_KEY_P = 35  # kVK_ANSI_P
_COMMAND_OPTION = (1 << 20) | (1 << 19)
_POLL_SECONDS = 0.25
_POLL_ATTEMPTS = 16  # ~4 s: heavy plug-ins such as VocAlign take seconds to show their editor


def _activate(app: str) -> None:
    try:
        subprocess.run(["open", "-a", app], check=True, capture_output=True, timeout=15)
    except (OSError, subprocess.SubprocessError) as exc:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"could not bring {app!r} to the front: {exc}",
            hint="Check the app name with --app, for example 'Ableton Live 12 Suite'.",
            exit_code=ExitCode.EXECUTION_FAILED,
        ) from exc


def _post_command_option_p() -> None:
    require_frontmost()
    cg = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    cg.CGEventCreateKeyboardEvent.restype = ctypes.c_void_p
    cg.CGEventCreateKeyboardEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint16, ctypes.c_bool]
    cg.CGEventSetFlags.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
    cg.CGEventPost.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    cg.CFRelease.argtypes = [ctypes.c_void_p]
    for key_down in (True, False):
        event = cg.CGEventCreateKeyboardEvent(None, _KEY_P, key_down)
        cg.CGEventSetFlags(event, _COMMAND_OPTION)
        cg.CGEventPost(0, event)
        cg.CFRelease(event)
        time.sleep(0.05)


def _is_open(windows: list[WindowInfo], device: str) -> bool:
    needle = device.casefold()
    # Only Live's own windows: a browser tab can carry the same name.
    return any(
        window.owner == PROCESS_NAME and needle in window.title.casefold() for window in windows
    )


def _wait_open(
    list_windows: Callable[[], list[WindowInfo]], device: str, sleep: Callable[[float], None]
) -> bool:
    for _ in range(_POLL_ATTEMPTS):
        sleep(_POLL_SECONDS)
        if _is_open(list_windows(), device):
            return True
    return False


def toggle_plugin_window(
    device: str,
    *,
    app: str = DEFAULT_APP,
    list_windows: Callable[[], list[WindowInfo]] = list_onscreen_windows,
    activate: Callable[[str], None] = _activate,
    post: Callable[[], None] = _post_command_option_p,
    sleep: Callable[[float], None] = time.sleep,
    platform: str = sys.platform,
) -> dict[str, Any]:
    """Toggle the selected device's plug-in window; the device must be selected in Live."""
    if not device.strip():
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message="device must not be empty",
            hint="Pass the device name shown in the plug-in window title to --device.",
            exit_code=ExitCode.INVALID_ARGUMENT,
        )
    if platform != "darwin":
        raise AppError(
            error_code=ErrorCode.UNSUPPORTED_OS,
            message=f"plug-in window toggling is not implemented on {platform}",
            hint="Run the command on macOS.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )
    open_before = _is_open(list_windows(), device)
    activate(app)
    sleep(0.5)
    post()
    open_after = open_before
    for _ in range(_POLL_ATTEMPTS):
        sleep(_POLL_SECONDS)
        open_after = _is_open(list_windows(), device)
        if open_after != open_before:
            break
    if open_after == open_before:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"plug-in window for {device!r} did not change state",
            hint=(
                "If the window was never opened in this Live session, run 'plugin-window open "
                "--track-index T --device-index D' first: Command+Option+P only shows or hides "
                "plug-in windows Live already made. Select the device in Live first. Allow the "
                "terminal app under System Settings > Privacy & Security > Accessibility, and "
                "grant Screen Recording."
            ),
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"open": open_before},
        )
    return {"device": device, "open_before": open_before, "open_after": open_after, "changed": True}


_PLUGIN_EDIT_ID = "TrackView.Device[{device}].TitleBar.PluginEdit"
_PRESS_SCRIPT = """
tell application "System Events" to tell process "Live"
  repeat with w in windows
    -- fetch the list once: looping over the expression itself hands out unusable references
    set els to entire contents of w
    repeat with r in els
      set e to contents of r
      try
        if (value of attribute "AXIdentifier" of e) is "{identifier}" then
          set was_on to ((value of e) as text) is "1"
          perform action "AXPress" of e
          if was_on then return "pressed_on"
          return "pressed"
        end if
      end try
    end repeat
  end repeat
  return ""
end tell
"""


def _press_plugin_edit(identifier: str) -> str:
    """Press the wrench checkbox: "pressed", "pressed_on" if it was on, "" if not found."""
    # Walking Live's whole accessibility tree takes seconds, so allow longer than a dialog read.
    result = subprocess.run(
        ["osascript", "-e", _PRESS_SCRIPT.format(identifier=identifier)],
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    if result.returncode != 0:
        raise OSError(result.stderr.strip() or "osascript failed")
    return result.stdout.strip()


def open_plugin_window(
    client: Any,
    track: int,
    device: int,
    *,
    app: str = DEFAULT_APP,
    list_windows: Callable[[], list[WindowInfo]] = list_onscreen_windows,
    activate: Callable[[str], None] = _activate,
    press: Callable[[str], str] = _press_plugin_edit,
    sleep: Callable[[float], None] = time.sleep,
    platform: str = sys.platform,
) -> dict[str, Any]:
    """Open a device's plug-in window, also one never opened in this Live session or hidden."""
    if platform != "darwin":
        raise AppError(
            error_code=ErrorCode.UNSUPPORTED_OS,
            message=f"plug-in window opening is not implemented on {platform}",
            hint="Run the command on macOS.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )
    client.view_show("detail_device")
    client.view_select(
        track_ref={"mode": "index", "index": track},
        device_ref={"mode": "index", "index": device},
    )
    name = client.device_parameters_list(
        track_ref={"mode": "index", "index": track},
        device_ref={"mode": "index", "index": device},
    )["device_name"]
    # Live titles a plug-in window "<device>/<track>"; the track tells instances apart.
    title = f"{name}/{client.tracks_list()['tracks'][track]['name']}"
    activate(app)
    sleep(0.5)
    # Read windows with Live in front: Live hides plug-in windows while another app is.
    if _is_open(list_windows(), title):
        return {
            "track_index": track,
            "device_index": device,
            "pressed": False,
            "already_open": True,
        }
    identifier = _PLUGIN_EDIT_ID.format(device=device)
    try:
        outcome = press(identifier)
        # The wrench stays on while Command+Option+P hides the window, so that press turned it
        # off; press again unless it showed the window after all.
        if outcome == "pressed_on" and not _wait_open(list_windows, title, sleep):
            outcome = press(identifier)
    except (OSError, subprocess.SubprocessError) as exc:
        outcome, cause = "", str(exc)
    else:
        cause = "no accessibility element with that identifier"
    if outcome not in {"pressed", "pressed_on"}:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=(
                f"could not press the plug-in window button of device {device} on track {track}"
            ),
            hint=(
                "Live now shows the device selected in Detail View. Remaining manual step: "
                "click the wrench (Show/Hide Plug-In Window) in the device title bar. To automate "
                "it, allow the terminal app under System Settings > Privacy & Security > "
                "Accessibility."
            ),
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"ax_identifier": identifier, "cause": cause},
        )
    return {"track_index": track, "device_index": device, "pressed": True, "already_open": False}
