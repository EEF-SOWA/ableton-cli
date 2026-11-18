from __future__ import annotations

from pathlib import Path

import pytest

from ableton_cli.errors import AppError
from ableton_cli.live_set import document_path, open_set, save_set

_SAVE_CHANGES = "T|Save changes to 'Untitled'?\nB|Yes\nB|No\nB|Cancel\n"


@pytest.fixture(autouse=True)
def _macos(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_set.sys.platform", "darwin")
    monkeypatch.setattr("ableton_cli.live_dialog.sys.platform", "darwin")


def test_document_path_reads_the_file_url() -> None:
    url = "file:///Users/me/Music/My%20Idea%20Project/My%20Idea.als\n"
    assert document_path(lambda _s: url) == "/Users/me/Music/My Idea Project/My Idea.als"
    assert document_path(lambda _s: "") is None


def test_save_refuses_a_set_without_a_file_and_clicks_save_otherwise() -> None:
    scripts: list[str] = []

    def never_saved(script: str) -> str:
        scripts.append(script)
        return ""

    with pytest.raises(AppError) as exc:
        save_set(never_saved, sleep=lambda _s: None)
    assert "never been saved" in exc.value.message
    assert not any("Save Live Set" in s for s in scripts)

    def saved(script: str) -> str:
        scripts.append(script)
        return "file:///tmp/a.als\n" if "AXDocument" in script else ""

    result = save_set(saved, sleep=lambda _s: None)
    assert result == {"saved": True, "path": "/tmp/a.als", "dialog": None}
    assert any('menu item "Save Live Set"' in s for s in scripts)


def test_open_leaves_the_save_changes_dialog_unless_told_to_discard(tmp_path: Path) -> None:
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")
    opened: list[list[str]] = []
    state = {"dialog": _SAVE_CHANGES, "doc": ""}
    clicks: list[str] = []

    def osascript(script: str) -> str:
        if "AXDocument" in script:
            return state["doc"]
        if script.startswith('tell application "System Events" to tell process "Live" to click'):
            clicks.append(script)
            state["dialog"], state["doc"] = "", f"file://{target}\n"
            return ""
        return state["dialog"]

    kept = open_set(
        str(target),
        discard_changes=False,
        run=opened.append,
        osascript=osascript,
        sleep=lambda _s: None,
    )
    assert opened == [["open", "-a", "Ableton Live 12 Suite", str(target)]]
    assert kept["opened"] is False and kept["dialog"]["buttons"] == ["Yes", "No", "Cancel"]
    assert clicks == []

    done = open_set(
        str(target),
        discard_changes=True,
        run=opened.append,
        osascript=osascript,
        sleep=lambda _s: None,
    )
    assert done == {"opened": True, "path": str(target), "discarded_changes": True, "dialog": None}
    assert 'description is "No"' in clicks[0]


def test_open_rejects_a_missing_or_non_als_file(tmp_path: Path) -> None:
    other = tmp_path / "notes.txt"
    other.write_text("x")
    for bad in (str(tmp_path / "missing.als"), str(other)):
        with pytest.raises(AppError):
            open_set(bad, discard_changes=False, run=lambda _c: None, osascript=lambda _s: "")
