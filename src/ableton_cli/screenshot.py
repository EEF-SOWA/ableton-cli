"""Capture the screen as a PNG through the platform screenshot tool."""

from __future__ import annotations

import subprocess
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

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


def capture_screenshot(*, path: Path | None = None, region: str | None = None) -> dict[str, Any]:
    target = (path or default_screenshot_path()).expanduser()
    if target.suffix.lower() != ".png":
        target = target.with_suffix(".png")
    validated_region = _validated_region(region) if region is not None else None

    # shortcut: macOS only, add Windows and Linux backends when someone needs them
    if sys.platform != "darwin":
        raise AppError(
            error_code=ErrorCode.UNSUPPORTED_OS,
            message=f"screenshot capture is not implemented on {sys.platform}",
            hint="Run the command on macOS, or capture the screen with the system tool.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )

    command = ["screencapture", "-x"]
    if validated_region is not None:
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

    return {"path": str(target), "bytes": size, "region": validated_region}
