"""Open or close a device's plug-in window with Live's Command+Option+P shortcut."""

from __future__ import annotations

import ctypes
import subprocess
import sys
import time
from collections.abc import Callable
from typing import Any

from .errors import AppError, ErrorCode, ExitCode
from .screenshot import WindowInfo, list_onscreen_windows

DEFAULT_APP = "Ableton Live 12 Suite"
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
    return any(needle in window.title.casefold() for window in windows)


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
                "If the window was never opened, open it once with the wrench icon in the device "
                "title bar: Command+Option+P may only show or hide plug-in windows. Select the "
                "device in Live first. Allow the terminal app under System Settings > "
                "Privacy & Security > Accessibility, and grant Screen Recording."
            ),
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"open": open_before},
        )
    return {"device": device, "open_before": open_before, "open_after": open_after, "changed": True}
