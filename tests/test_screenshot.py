from __future__ import annotations

import subprocess
from pathlib import Path
from types import SimpleNamespace

import pytest

from ableton_cli.errors import AppError
from ableton_cli.screenshot import WindowInfo, capture_screenshot, find_window


class _Completed:
    def __init__(self, returncode: int = 0, stderr: str = "") -> None:
        self.returncode = returncode
        self.stdout = ""
        self.stderr = stderr


def _fake_screencapture(monkeypatch, calls: list[list[str]], *, returncode: int = 0):
    def run(command, **kwargs):  # noqa: ANN001, ANN003
        calls.append(list(command))
        Path(command[-1]).write_bytes(b"png-bytes")
        return _Completed(returncode=returncode, stderr="boom" if returncode else "")

    monkeypatch.setattr("ableton_cli.screenshot.subprocess.run", run)
    monkeypatch.setattr("ableton_cli.screenshot.sys", SimpleNamespace(platform="darwin"))


def test_capture_screenshot_writes_png_and_reports_size(monkeypatch, tmp_path: Path) -> None:
    calls: list[list[str]] = []
    _fake_screencapture(monkeypatch, calls)

    result = capture_screenshot(path=tmp_path / "shot")

    expected_path = tmp_path / "shot.png"
    assert calls == [["screencapture", "-x", str(expected_path)]]
    assert result == {"path": str(expected_path), "bytes": 9, "region": None, "window": None}


def test_capture_screenshot_passes_region(monkeypatch, tmp_path: Path) -> None:
    calls: list[list[str]] = []
    _fake_screencapture(monkeypatch, calls)

    result = capture_screenshot(path=tmp_path / "shot.png", region="0, 0, 1440, 900")

    assert calls[0][:3] == ["screencapture", "-x", "-R"]
    assert calls[0][3] == "0,0,1440,900"
    assert result["region"] == "0,0,1440,900"


def test_capture_screenshot_rejects_bad_region(tmp_path: Path) -> None:
    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "shot.png", region="0,0,0,900")

    assert excinfo.value.error_code == "INVALID_ARGUMENT"


def test_capture_screenshot_reports_screencapture_failure(monkeypatch, tmp_path: Path) -> None:
    calls: list[list[str]] = []
    _fake_screencapture(monkeypatch, calls, returncode=1)

    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "shot.png")

    assert "Screen Recording" in (excinfo.value.hint or "")
    assert excinfo.value.details["stderr"] == "boom"


def test_capture_screenshot_rejects_other_platforms(monkeypatch, tmp_path: Path) -> None:
    monkeypatch.setattr("ableton_cli.screenshot.sys", SimpleNamespace(platform="linux"))

    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "shot.png")

    assert excinfo.value.error_code == "UNSUPPORTED_OS"


def test_screencapture_timeout_is_reported(monkeypatch, tmp_path: Path) -> None:
    def run(command, **kwargs):  # noqa: ANN001, ANN003
        raise subprocess.TimeoutExpired(cmd=command, timeout=30)

    monkeypatch.setattr("ableton_cli.screenshot.subprocess.run", run)
    monkeypatch.setattr("ableton_cli.screenshot.sys", SimpleNamespace(platform="darwin"))

    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "shot.png")

    assert excinfo.value.error_code == "TIMEOUT"


WINDOWS = [
    WindowInfo(owner="Live", title="Set", number=101, x=0, y=38, width=1800, height=1072),
    WindowInfo(owner="Live", title="Silk", number=202, x=1000, y=200, width=600, height=500),
    WindowInfo(owner="Dock", title="", number=303, x=0, y=0, width=1800, height=24),
]


def test_find_window_matches_title_case_insensitively() -> None:
    assert find_window(WINDOWS, "silk") == WINDOWS[1]


def test_find_window_prefers_largest_match() -> None:
    assert find_window(WINDOWS, "live") == WINDOWS[0]


def test_find_window_reports_missing_window_with_hint() -> None:
    with pytest.raises(AppError) as excinfo:
        find_window(WINDOWS, "Serum")

    assert excinfo.value.error_code == "INVALID_ARGUMENT"
    assert "wrench" in (excinfo.value.hint or "")


def test_capture_window_passes_matched_window_id(monkeypatch, tmp_path: Path) -> None:
    calls: list[list[str]] = []
    _fake_screencapture(monkeypatch, calls)
    monkeypatch.setattr("ableton_cli.screenshot.list_onscreen_windows", lambda: WINDOWS)

    result = capture_screenshot(path=tmp_path / "shot.png", window="Silk")

    assert calls[0][:5] == ["screencapture", "-x", "-l", "202", "-o"]
    assert result["region"] is None
    assert result["window"] == "Silk"


def test_capture_window_and_region_are_exclusive(tmp_path: Path) -> None:
    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "shot.png", region="0,0,10,10", window="Silk")

    assert excinfo.value.error_code == "INVALID_ARGUMENT"


def test_capture_window_without_window_id_is_rejected(monkeypatch, tmp_path: Path) -> None:
    calls: list[list[str]] = []
    _fake_screencapture(monkeypatch, calls)
    monkeypatch.setattr(
        "ableton_cli.screenshot.list_onscreen_windows",
        lambda: [WindowInfo(owner="Live", title="Silk", number=0, x=0, y=0, width=600, height=500)],
    )

    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "shot.png", window="Silk")

    assert excinfo.value.error_code == "INVALID_ARGUMENT"
    assert calls == []


def test_missing_screencapture_is_a_config_error(monkeypatch, tmp_path: Path) -> None:  # noqa: ANN001
    def missing(*_args: object, **_kwargs: object) -> None:
        raise FileNotFoundError("screencapture")

    monkeypatch.setattr("ableton_cli.screenshot.sys.platform", "darwin")
    monkeypatch.setattr("ableton_cli.screenshot.subprocess.run", missing)
    with pytest.raises(AppError) as excinfo:
        capture_screenshot(path=tmp_path / "a.png")
    assert excinfo.value.error_code == "CONFIG_INVALID"
