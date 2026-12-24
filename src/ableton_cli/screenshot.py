"""Capture the screen as a PNG through the platform screenshot tool."""

from __future__ import annotations

import ctypes
import subprocess
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, NamedTuple

from .errors import AppError, ErrorCode, ExitCode

_SCREEN_RECORDING_HINT = (
    "Grant Screen Recording permission to the terminal running ableton-cli in "
    "System Settings > Privacy & Security > Screen Recording."
)


def _invalid_argument(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def default_screenshot_path() -> Path:
    stamp = datetime.now(UTC).strftime("%Y%m%d-%H%M%S")
    return Path(tempfile.gettempdir()) / f"ableton-live-{stamp}.png"


class WindowInfo(NamedTuple):
    owner: str
    title: str
    number: int
    x: int
    y: int
    width: int
    height: int


_CF_UTF8 = 0x08000100
_CF_FLOAT64 = 6
_CG_ON_SCREEN_ONLY = 1
_CG_NULL_WINDOW = 0


def _core_libs() -> tuple[ctypes.CDLL, ctypes.CDLL]:
    cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
    ptr = ctypes.c_void_p
    cg.CGWindowListCopyWindowInfo.restype = ptr
    cg.CGWindowListCopyWindowInfo.argtypes = [ctypes.c_uint32, ctypes.c_uint32]
    cf.CFArrayGetCount.restype = ctypes.c_long
    cf.CFArrayGetCount.argtypes = [ptr]
    cf.CFArrayGetValueAtIndex.restype = ptr
    cf.CFArrayGetValueAtIndex.argtypes = [ptr, ctypes.c_long]
    cf.CFDictionaryGetValue.restype = ptr
    cf.CFDictionaryGetValue.argtypes = [ptr, ptr]
    cf.CFStringCreateWithCString.restype = ptr
    cf.CFStringCreateWithCString.argtypes = [ptr, ctypes.c_char_p, ctypes.c_uint32]
    cf.CFStringGetCString.restype = ctypes.c_bool
    cf.CFStringGetCString.argtypes = [ptr, ctypes.c_char_p, ctypes.c_long, ctypes.c_uint32]
    cf.CFNumberGetValue.restype = ctypes.c_bool
    cf.CFNumberGetValue.argtypes = [ptr, ctypes.c_int, ctypes.c_void_p]
    cf.CFRelease.argtypes = [ptr]
    return cg, cf


def _dict_value(cf: ctypes.CDLL, dictionary: int | None, key: str) -> int | None:
    cf_key = cf.CFStringCreateWithCString(None, key.encode(), _CF_UTF8)
    try:
        return cf.CFDictionaryGetValue(dictionary, cf_key)
    finally:
        cf.CFRelease(cf_key)


def _string(cf: ctypes.CDLL, value: int | None) -> str:
    if not value:
        return ""
    buffer = ctypes.create_string_buffer(4096)
    if not cf.CFStringGetCString(value, buffer, len(buffer), _CF_UTF8):
        return ""
    return buffer.value.decode("utf-8", "replace")


def _number(cf: ctypes.CDLL, value: int | None) -> int:
    if not value:
        return 0
    out = ctypes.c_double()
    cf.CFNumberGetValue(value, _CF_FLOAT64, ctypes.byref(out))
    return int(out.value)


def list_onscreen_windows() -> list[WindowInfo]:
    cg, cf = _core_libs()
    array = cg.CGWindowListCopyWindowInfo(_CG_ON_SCREEN_ONLY, _CG_NULL_WINDOW)
    if not array:
        return []
    try:
        windows: list[WindowInfo] = []
        for index in range(cf.CFArrayGetCount(array)):
            info = cf.CFArrayGetValueAtIndex(array, index)
            bounds = _dict_value(cf, info, "kCGWindowBounds")
            if not bounds:
                continue
            windows.append(
                WindowInfo(
                    owner=_string(cf, _dict_value(cf, info, "kCGWindowOwnerName")),
                    title=_string(cf, _dict_value(cf, info, "kCGWindowName")),
                    number=_number(cf, _dict_value(cf, info, "kCGWindowNumber")),
                    x=_number(cf, _dict_value(cf, bounds, "X")),
                    y=_number(cf, _dict_value(cf, bounds, "Y")),
                    width=_number(cf, _dict_value(cf, bounds, "Width")),
                    height=_number(cf, _dict_value(cf, bounds, "Height")),
                )
            )
        return windows
    finally:
        cf.CFRelease(array)


def find_window(windows: list[WindowInfo], query: str) -> WindowInfo:
    needle = query.casefold()
    matches = [w for w in windows if needle in w.title.casefold() or needle in w.owner.casefold()]
    if not matches:
        raise _invalid_argument(
            f"no on-screen window matches {query!r}",
            "Open the plug-in window in Live with the wrench icon in the device title bar, "
            "then retry. Screen Recording permission is needed to read window titles.",
        )
    return max(matches, key=lambda w: w.width * w.height)


def _validated_region(region: str) -> str:
    parts = [part.strip() for part in region.split(",")]
    if len(parts) != 4:
        raise _invalid_argument(
            f"region must be four integers x,y,w,h, got {region!r}",
            "Pass a region such as '0,0,1440,900'.",
        )
    try:
        values = [int(part) for part in parts]
    except ValueError as exc:
        raise _invalid_argument(
            f"region must contain integers, got {region!r}",
            "Pass a region such as '0,0,1440,900'.",
        ) from exc
    if values[2] <= 0 or values[3] <= 0:
        raise _invalid_argument(
            f"region width and height must be positive, got {region!r}",
            "Pass a region such as '0,0,1440,900'.",
        )
    return ",".join(str(value) for value in values)


def capture_screenshot(
    *, path: Path | None = None, region: str | None = None, window: str | None = None
) -> dict[str, Any]:
    target = (path or default_screenshot_path()).expanduser()
    if target.suffix.lower() != ".png":
        target = target.with_suffix(".png")
    if region is not None and window is not None:
        raise _invalid_argument(
            "pass either region or window, not both",
            "Use --region for a screen rectangle or --window for a window title.",
        )
    validated_region = _validated_region(region) if region is not None else None

    # shortcut: macOS only, add Windows and Linux backends when someone needs them
    if sys.platform != "darwin":
        raise AppError(
            error_code=ErrorCode.UNSUPPORTED_OS,
            message=f"screenshot capture is not implemented on {sys.platform}",
            hint="Run the command on macOS, or capture the screen with the system tool.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )

    window_title = None
    window_number = 0
    if window is not None:
        found = find_window(list_onscreen_windows(), window)
        if not found.number:
            raise _invalid_argument(
                f"could not read a window id for {window!r}",
                "Grant Screen Recording permission, then retry the capture.",
            )
        window_number = found.number
        window_title = found.title or found.owner

    command = ["screencapture", "-x"]
    if window_number:
        # -l captures that window's own buffer, so overlapping windows stay out of the image.
        command.extend(["-l", str(window_number), "-o"])
    elif validated_region is not None:
        command.extend(["-R", validated_region])
    command.append(str(target))

    try:
        completed = subprocess.run(command, capture_output=True, text=True, timeout=30, check=False)
    except subprocess.TimeoutExpired as exc:
        raise AppError(
            error_code=ErrorCode.TIMEOUT,
            message="screencapture did not finish within 30 seconds",
            hint="Retry the capture, or close the screen-sharing session that may block it.",
            exit_code=ExitCode.TIMEOUT,
        ) from exc
    except FileNotFoundError as exc:
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message="screencapture was not found",
            hint="Verify that /usr/sbin/screencapture exists and is on PATH.",
            exit_code=ExitCode.CONFIG_INVALID,
        ) from exc
    except OSError as exc:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"could not run screencapture: {exc}",
            hint="Verify that /usr/sbin/screencapture exists on this machine.",
            exit_code=ExitCode.EXECUTION_FAILED,
        ) from exc

    if completed.returncode != 0:
        detail = (completed.stderr or completed.stdout).strip()
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"screencapture failed with exit code {completed.returncode}: {detail}",
            hint=_SCREEN_RECORDING_HINT,
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"path": str(target), "stderr": detail},
        )

    size = target.stat().st_size if target.exists() else 0
    if size == 0:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"screencapture produced no image at {target}",
            hint=_SCREEN_RECORDING_HINT,
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"path": str(target)},
        )

    return {"path": str(target), "bytes": size, "region": validated_region, "window": window_title}
