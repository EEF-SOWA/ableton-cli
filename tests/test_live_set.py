from __future__ import annotations

import sys
from collections.abc import Callable
from pathlib import Path
from types import SimpleNamespace

import pytest

from ableton_cli.errors import AppError, ExitCode
from ableton_cli.live_set import (
    document_path,
    export_audio,
    hide_live,
    new_set,
    open_set,
    restart_set,
    save_set,
    save_set_as,
    start_set,
)

_SAVE_CHANGES = "T|Save changes to 'Untitled'?\nB|Yes\nB|No\nB|Cancel\n"

# These fake Live's AXDocument as file://<tmp_path>, a URL only a POSIX path makes.
_posix_tmp_path = pytest.mark.skipif(
    sys.platform == "win32", reason="live-set is macOS only and reads POSIX file URLs"
)


@pytest.fixture(autouse=True)
def _macos(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("ableton_cli.live_set.sys", SimpleNamespace(platform="darwin"))
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="darwin"))


def test_document_path_reads_the_file_url() -> None:
    url = "file:///Users/me/Music/My%20Idea%20Project/My%20Idea.als\n"
    assert document_path(lambda _s: url) == "/Users/me/Music/My Idea Project/My Idea.als"
    assert document_path(lambda _s: "") is None


def test_document_path_is_nfc_for_decomposed_names() -> None:
    import unicodedata

    name = "/Users/me/너를 사랑해.als"
    url = "file://" + unicodedata.normalize("NFD", name)
    assert document_path(lambda _s: url) == name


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
    assert result == {"saved": True, "path": "/tmp/a.als", "dialogs": []}
    assert any('menu item "Save Live Set"' in s for s in scripts)


@_posix_tmp_path
def test_open_fails_on_the_save_changes_dialog_unless_told_what_to_do(tmp_path: Path) -> None:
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

    with pytest.raises(AppError) as exc:
        open_set(str(target), run=opened.append, osascript=osascript, sleep=lambda _s: None)
    assert opened == [["open", "-a", "Ableton Live 12 Suite", str(target)]]
    assert exc.value.error_code == "CONFIRMATION_REQUIRED"
    assert "Save changes to 'Untitled'?" in exc.value.message
    assert exc.value.details["dialog"]["buttons"] == ["Yes", "No", "Cancel"]
    assert clicks == []

    done = open_set(
        str(target),
        unsaved="discard",
        run=opened.append,
        osascript=osascript,
        sleep=lambda _s: None,
    )
    assert done == {
        "opened": True,
        "path": str(target),
        "dialogs": [
            {
                "text": "Save changes to 'Untitled'?",
                "buttons": ["Yes", "No", "Cancel"],
                "clicked": "No",
            }
        ],
    }
    assert 'description is "No"' in clicks[0]


@_posix_tmp_path
def test_open_without_a_dialog_returns_an_empty_list(tmp_path: Path) -> None:
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")

    def osascript(script: str) -> str:
        return f"file://{target}\n" if "AXDocument" in script else ""

    result = open_set(str(target), run=lambda _c: None, osascript=osascript, sleep=lambda _s: None)
    assert result == {"opened": True, "path": str(target), "dialogs": []}


def test_open_rejects_a_missing_or_non_als_file(tmp_path: Path) -> None:
    other = tmp_path / "notes.txt"
    other.write_text("x")
    for bad in (str(tmp_path / "missing.als"), str(other)):
        with pytest.raises(AppError) as exc:
            open_set(bad, run=lambda _c: None, osascript=lambda _s: "")
        assert exc.value.error_code == "INVALID_ARGUMENT"
        assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT


@_posix_tmp_path
def test_restart_saves_quits_answers_dialogs_reopens_and_waits_for_ping(tmp_path: Path) -> None:
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")
    events: list[str] = []
    state = {"dialog": "", "up": False}

    def osascript(script: str) -> str:
        if "AXDocument" in script:
            return f"file://{target}\n"
        if "Save Live Set" in script:
            events.append("save")
            return ""
        if script.startswith('tell application "System Events" to tell process "Live" to click'):
            events.append(script.rsplit('"', 2)[1])
            state["dialog"] = ""
            return ""
        return state["dialog"]

    def restart(*, app: str, quit_dialogs, allow_force_kill: bool) -> dict[str, object]:
        events.append("quit")
        state["dialog"] = "T|Save changes to 'Idea'?\nB|Yes\nB|No\nB|Cancel\n"
        quit_dialogs()
        events.append("launch")
        state["dialog"] = (
            "T|Live unexpectedly quit while you were working. Recover your work?\nB|No\nB|Yes\n"
        )
        return {"force_killed": False}

    def open_file(path: str, **kwargs) -> dict[str, object]:
        events.append(f"open {path}")
        return {"opened": True}

    def ping() -> bool:
        events.append("ping")
        return True

    result = restart_set(
        ping=ping,
        save=True,
        unsaved="save",
        osascript=osascript,
        sleep=lambda _s: None,
        restart=restart,
        open_file=open_file,
    )

    assert events == ["save", "quit", "Yes", "launch", "No", "ping", f"open {target}", "ping"]
    assert result["path"] == str(target) and result["opened"] is True and result["ready"] is True
    assert [d["clicked"] for d in result["dialogs"]] == ["Yes", "No"]


def test_restart_times_out_when_ping_never_answers(tmp_path: Path) -> None:
    with pytest.raises(AppError) as exc:
        restart_set(
            ping=lambda: False,
            osascript=lambda _s: "",
            sleep=lambda _s: None,
            restart=lambda **_k: {"force_killed": False},
            wait_seconds=1.0,
        )
    assert exc.value.error_code == "TIMEOUT"


def test_restart_rejects_a_missing_path_before_quitting(tmp_path: Path) -> None:
    def restart(**_k: object) -> dict[str, object]:
        raise AssertionError("must not quit Live")

    with pytest.raises(AppError):
        restart_set(
            ping=lambda: True,
            path=str(tmp_path / "missing.als"),
            restart=restart,
            osascript=lambda _s: "",
        )


def test_restart_does_not_ping_while_the_set_is_still_loading(tmp_path: Path) -> None:
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")
    pings: list[str] = []

    def ping() -> bool:
        pings.append("ping")
        return True

    with pytest.raises(AppError) as exc:
        restart_set(
            ping=ping,
            path=str(target),
            osascript=lambda _s: "",
            sleep=lambda _s: None,
            restart=lambda **_k: {"force_killed": False},
            open_file=lambda _p, **_k: {"opened": False},
            wait_seconds=1.0,
        )
    assert exc.value.error_code == "TIMEOUT"
    assert pings == ["ping"]  # only the wait before the open


@_posix_tmp_path
def test_open_matches_symlinked_document_path(tmp_path: Path) -> None:
    real_dir = tmp_path / "real"
    real_dir.mkdir()
    target = real_dir / "Idea.als"
    target.write_bytes(b"x")
    link_dir = tmp_path / "link"
    link_dir.symlink_to(real_dir)
    symlink_path = link_dir / "Idea.als"

    def osascript(script: str) -> str:
        return f"file://{symlink_path}\n" if "AXDocument" in script else ""

    result = open_set(
        str(symlink_path), run=lambda _c: None, osascript=osascript, sleep=lambda _s: None
    )
    assert result == {"opened": True, "path": str(target.resolve()), "dialogs": []}


def test_save_and_restart_wrap_osascript_oserror_as_internal_error() -> None:
    def broken(_script: str) -> str:
        raise OSError("osascript disabled")

    with pytest.raises(AppError) as save_exc:
        save_set(broken, sleep=lambda _s: None)
    assert save_exc.value.error_code == "INTERNAL_ERROR"
    assert save_exc.value.exit_code == ExitCode.EXECUTION_FAILED
    assert "Could not read Live's open Set" in save_exc.value.message

    def save_fails(script: str) -> str:
        if "AXDocument" in script:
            return "file:///tmp/a.als\n"
        raise OSError("save failed")

    with pytest.raises(AppError) as save_click_exc:
        save_set(save_fails, sleep=lambda _s: None)
    assert save_click_exc.value.error_code == "INTERNAL_ERROR"
    assert save_click_exc.value.exit_code == ExitCode.EXECUTION_FAILED
    assert "Could not save Live's open Set" in save_click_exc.value.message

    with pytest.raises(AppError) as restart_exc:
        restart_set(ping=lambda: True, osascript=broken, sleep=lambda _s: None)
    assert restart_exc.value.error_code == "INTERNAL_ERROR"
    assert restart_exc.value.exit_code == ExitCode.EXECUTION_FAILED
    assert "Could not read Live's open Set" in restart_exc.value.message


def test_hide_live_hides_and_reports_not_running() -> None:
    scripts: list[str] = []

    def hide_ok(script: str) -> str:
        scripts.append(script)
        return "hidden\n"

    assert hide_live(osascript=hide_ok) == {"hidden": True}
    assert "set visible of process" in scripts[0]

    with pytest.raises(AppError) as exc:
        hide_live(osascript=lambda _s: "not_running\n")
    assert exc.value.error_code == "INTERNAL_ERROR"
    assert "not running" in exc.value.message


@_posix_tmp_path
def test_open_and_restart_headless_use_background_launch_and_hide(tmp_path: Path) -> None:
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")
    cmds: list[list[str]] = []
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        if "AXDocument" in script:
            return f"file://{target}\n"
        if "set visible" in script:
            return "hidden\n"
        return ""

    res = open_set(
        str(target),
        headless=True,
        run=cmds.append,
        osascript=osascript,
        sleep=lambda _s: None,
    )
    assert res["opened"] is True
    assert cmds == [["open", "-g", "-j", "-a", "Ableton Live 12 Suite", str(target)]]
    assert any("set visible of process" in s for s in scripts)

    restart_calls: list[dict[str, object]] = []
    scripts.clear()

    def fake_restart(**kwargs: object) -> dict[str, object]:
        restart_calls.append(kwargs)
        return {"force_killed": False}

    restarted = restart_set(
        ping=lambda: True,
        path=str(target),
        headless=True,
        osascript=osascript,
        sleep=lambda _s: None,
        restart=fake_restart,
        open_file=lambda _p, **kw: {"opened": kw.get("headless", False)},
    )
    assert restart_calls[0]["headless"] is True
    assert restarted["opened"] is True
    assert any("set visible of process" in s for s in scripts)


@_posix_tmp_path
def test_start_set_launches_headless_answers_dialog_and_opens_set(tmp_path: Path) -> None:
    target = tmp_path / "Idea.als"
    target.write_bytes(b"x")
    cmds: list[list[str]] = []
    state = {"dialog": "T|Audio is disabled\nB|OK\n", "pings": 0}
    clicks: list[str] = []

    def ping() -> bool:
        state["pings"] += 1
        return not state["dialog"]

    def osascript(script: str) -> str:
        if "set visible" in script:
            return "hidden\n"
        if 'description is "OK"' in script:
            clicks.append("OK")
            state["dialog"] = ""
            return ""
        return state["dialog"]

    result = start_set(
        ping=ping,
        path=str(target),
        headless=True,
        pgrep=lambda _app: [],
        run=cmds.append,
        osascript=osascript,
        sleep=lambda _s: None,
        open_file=lambda _p, **kw: {"opened": kw.get("headless") is True},
    )
    assert cmds == [["open", "-g", "-j", "-a", "Ableton Live 12 Suite"]]
    assert clicks == ["OK"]
    assert result["already_running"] is False
    assert result["headless"] is True
    assert result["hidden"] is True
    assert result["opened"] is True
    assert result["ready"] is True

    cmds.clear()
    already = start_set(
        ping=lambda: True,
        headless=True,
        pgrep=lambda _app: [999],
        run=cmds.append,
        osascript=osascript,
        sleep=lambda _s: None,
    )
    assert cmds == []
    assert already["already_running"] is True
    assert already["hidden"] is True


class _FakeLive:
    """Answers the System Events scripts of the File-menu GUI paths."""

    def __init__(self) -> None:
        self.windows: set[str] = set()
        self.doc = ""
        self.dialog = ""
        self.scripts: list[str] = []
        self.on_menu: dict[str, Callable[[], None]] = {}
        self.on_save: Callable[[str, str], None] = lambda _folder, _name: None

    def __call__(self, script: str) -> str:
        self.scripts.append(script)
        if "get enabled of menu item" in script:
            return "true\n"
        if "click menu item" in script:
            item = script.split('menu item "')[1].split('"')[0]
            self.on_menu.get(item, lambda: None)()
            return ""
        if "exists window" in script:
            name = script.split('exists window "')[1].split('"')[0]
            return "true\n" if name in self.windows else "false\n"
        if "Base.FinalButtonsBox.ExportButton" in script:
            self.windows.add("Save")
            return "pressed\n"
        if "PathTextField" in script:
            folder = script.split('set value of f to "')[1].split('"')[0]
            name = script.split('window "Save" to "')[1].split('"')[0]
            self.windows.clear()
            self.on_save(folder, name)
            return "saved\n"
        if "AXDocument" in script:
            return self.doc
        if "static text" in script:
            return self.dialog
        return ""


@_posix_tmp_path
def test_export_audio_presses_export_fills_the_save_panel_and_lists_new_files(
    tmp_path: Path,
) -> None:
    folder = tmp_path.resolve()
    (folder / "demo.old").write_bytes(b"old")
    live = _FakeLive()
    live.on_menu["Export Audio/Video..."] = lambda: live.windows.add("Export Audio/Video")

    def save(saved_folder: str, name: str) -> None:
        (Path(saved_folder) / name).write_bytes(b"wav")
        (Path(saved_folder) / "demo.mp3").write_bytes(b"mp3")

    live.on_save = save
    result = export_audio(
        str(tmp_path / "demo.wav"), ping=lambda: True, osascript=live, sleep=lambda _s: None
    )
    assert result == {
        "exported": True,
        "path": str(tmp_path / "demo.wav"),
        "files": [str(folder / "demo.mp3"), str(folder / "demo.wav")],
        "via": "gui",
    }
    assert any(f'set value of f to "{folder}"' in s for s in live.scripts)


@_posix_tmp_path
def test_export_audio_refuses_existing_or_relative_destinations_before_any_gui(
    tmp_path: Path,
) -> None:
    (tmp_path / "taken.wav").write_bytes(b"x")
    live = _FakeLive()
    for bad in (str(tmp_path / "taken.wav"), "demo.wav", str(tmp_path / "missing" / "a.wav")):
        with pytest.raises(AppError) as exc:
            export_audio(bad, ping=lambda: True, osascript=live, sleep=lambda _s: None)
        assert exc.value.error_code == "INVALID_ARGUMENT"
        assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT
    assert live.scripts == []


@_posix_tmp_path
def test_save_set_as_saves_through_the_panel_and_checks_the_open_set(tmp_path: Path) -> None:
    live = _FakeLive()
    live.on_menu["Save Live Set As..."] = lambda: live.windows.add("Save")

    def save(saved_folder: str, name: str) -> None:
        live.doc = f"file://{saved_folder}/{name}\n"

    live.on_save = save
    target = str(tmp_path / "Idea.als")
    assert save_set_as(target, osascript=live, sleep=lambda _s: None) == {
        "saved": True,
        "path": target,
        "via": "gui",
    }

    def save_in_project(saved_folder: str, name: str) -> None:
        live.doc = f"file://{saved_folder}/Idea Project/{name}\n"

    live.on_save = save_in_project
    # Outside a project folder Live makes "<name> Project"; the real path is returned.
    assert save_set_as(str(tmp_path / "Idea.als"), osascript=live, sleep=lambda _s: None)[
        "path"
    ] == str(tmp_path.resolve() / "Idea Project" / "Idea.als")
    with pytest.raises(AppError) as exc:
        save_set_as(str(tmp_path / "Idea2.als"), osascript=live, sleep=lambda _s: None)
    assert "Idea Project" in exc.value.message
    with pytest.raises(AppError) as exc:
        save_set_as(str(tmp_path / "Idea.wav"), osascript=live, sleep=lambda _s: None)
    assert exc.value.error_code == "INVALID_ARGUMENT"


def test_new_set_cancels_the_save_changes_dialog_and_fails() -> None:
    live = _FakeLive()
    live.doc = "file:///tmp/a.als\n"
    live.on_menu["New Live Set"] = lambda: setattr(live, "dialog", _SAVE_CHANGES)
    with pytest.raises(AppError) as exc:
        new_set(ping=lambda: True, osascript=live, sleep=lambda _s: None)
    assert exc.value.error_code == "CONFIRMATION_REQUIRED"
    assert "live-set save" in (exc.value.hint or "")
    assert exc.value.details["clicked"] == "Cancel"
    assert any('description is "Cancel"' in s for s in live.scripts)


def test_new_set_waits_for_an_untitled_set_and_ping() -> None:
    live = _FakeLive()
    live.doc = "file:///tmp/a.als\n"
    live.on_menu["New Live Set"] = lambda: setattr(live, "doc", "")
    pings = iter([False, True])
    assert new_set(ping=lambda: next(pings), osascript=live, sleep=lambda _s: None) == {
        "created": True,
        "via": "gui",
    }


@pytest.mark.parametrize(
    ("unsaved", "allowed"), [("fail", False), ("save", False), ("discard", True)]
)
def test_restart_allows_a_force_kill_only_when_discarding(unsaved: str, allowed: bool) -> None:
    seen: list[object] = []

    def restart(**kwargs: object) -> dict[str, object]:
        seen.append(kwargs["allow_force_kill"])
        return {"force_killed": False}

    restart_set(
        ping=lambda: True,
        unsaved=unsaved,
        osascript=lambda _s: "",
        sleep=lambda _s: None,
        restart=restart,
    )
    assert seen == [allowed]


def test_restart_leaves_the_recovery_dialog_alone_after_a_force_kill() -> None:
    state = {"dialog": ""}
    clicks: list[str] = []

    def osascript(script: str) -> str:
        if "description is" in script:
            clicks.append(script)
        return state["dialog"] if "static text" in script else ""

    def restart(**_kwargs: object) -> dict[str, object]:
        state["dialog"] = "T|Live unexpectedly quit. Recover your work?\nB|No\nB|Yes\n"
        return {"force_killed": True}

    with pytest.raises(AppError) as exc:
        restart_set(
            ping=lambda: True,
            unsaved="discard",
            osascript=osascript,
            sleep=lambda _s: None,
            restart=restart,
        )
    assert exc.value.error_code == "CONFIRMATION_REQUIRED"
    assert clicks == []


@_posix_tmp_path
def test_save_set_as_refuses_an_existing_set_in_the_new_project_folder(tmp_path: Path) -> None:
    (tmp_path / "Idea Project").mkdir()
    (tmp_path / "Idea Project" / "Idea.als").write_bytes(b"x")
    live = _FakeLive()
    for bad in (str(tmp_path / "Idea.als"), str(tmp_path / "a\nb.als")):
        with pytest.raises(AppError) as exc:
            save_set_as(bad, osascript=live, sleep=lambda _s: None)
        assert exc.value.error_code == "INVALID_ARGUMENT"
    assert live.scripts == []


def _save_with_dialog(text: str) -> dict[str, object]:
    state = {"dialog": f"T|{text}\nB|OK\n"}

    def osascript(script: str) -> str:
        if "AXDocument" in script:
            return "file:///tmp/a.als\n"
        if "description is" in script:
            state["dialog"] = ""
        return state["dialog"] if "static text" in script else ""

    return save_set(osascript, sleep=lambda _s: None)


def test_save_reports_an_error_dialog_instead_of_success() -> None:
    assert _save_with_dialog("Audio is disabled")["saved"] is True
    for text in ("The document could not be saved.", "Disk is missing", "Something odd"):
        with pytest.raises(AppError) as exc:
            _save_with_dialog(text)
        assert text in exc.value.message
        assert exc.value.details["saved"] is False
        assert exc.value.exit_code == ExitCode.EXECUTION_FAILED


def test_save_fails_when_the_dialog_check_cannot_read_live(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("ableton_cli.live_set.SAVE_WAIT_SECONDS", 0.0)

    def osascript(script: str) -> str:
        if "static text" in script:
            raise OSError("no window")
        return "file:///tmp/a.als\n"

    with pytest.raises(AppError, match="Could not read Live's window"):
        save_set(osascript, sleep=lambda _s: None)


def test_save_panel_stops_when_live_loses_the_front(tmp_path: Path) -> None:
    live = _FakeLive()
    live.on_menu["Save Live Set As..."] = lambda: live.windows.add("Save")

    def osascript(script: str) -> str:
        return "not_frontmost\n" if "PathTextField" in script else live(script)

    with pytest.raises(AppError, match="not the frontmost app"):
        save_set_as(str(tmp_path / "Idea.als"), osascript=osascript, sleep=lambda _s: None)


def test_save_fails_when_clicking_the_error_dialog_away_times_out() -> None:
    state = {"dialog": "T|The document could not be saved.\nB|OK\n"}

    def osascript(script: str) -> str:
        if "AXDocument" in script:
            return "file:///tmp/a.als\n"
        if "description is" in script:
            state["dialog"] = ""
            raise AppError(error_code="TIMEOUT", message="slow")
        return state["dialog"] if "static text" in script else ""

    with pytest.raises(AppError, match="could not be saved") as exc:
        save_set(osascript, sleep=lambda _s: None)
    assert exc.value.details["saved"] is False


@_posix_tmp_path
def test_save_set_as_inside_a_live_project_ignores_a_nested_project(tmp_path: Path) -> None:
    (tmp_path / "Ableton Project Info").mkdir()
    folder = tmp_path / "Drafts"
    (folder / "Idea Project").mkdir(parents=True)
    (folder / "Idea Project" / "Idea.als").write_bytes(b"x")
    live = _FakeLive()
    live.on_menu["Save Live Set As..."] = lambda: live.windows.add("Save")
    live.on_save = lambda saved, name: setattr(live, "doc", f"file://{saved}/{name}\n")
    target = str(folder.resolve() / "Idea.als")
    assert save_set_as(target, osascript=live, sleep=lambda _s: None)["path"] == target
