from __future__ import annotations

import sys
from datetime import datetime
from pathlib import Path

import pytest

from ableton_cli.errors import AppError
from ableton_cli.installer import (
    REMOTE_SCRIPT_BACKUP_DIR_NAME,
    REMOTE_SCRIPT_DIR_NAME,
    install_remote_script,
)


class _PlatformPathsStub:
    def __init__(self, candidates: list[Path]) -> None:
        self._candidates = candidates

    def remote_script_candidate_dirs(self) -> list[Path]:
        return self._candidates

    def claude_home_dir(self) -> Path:
        return Path("/unused")

    def cursor_home_dir(self) -> Path:
        return Path("/unused")


def test_install_remote_script_is_idempotent_and_backs_up(monkeypatch, tmp_path: Path) -> None:
    source_root = tmp_path / "source" / REMOTE_SCRIPT_DIR_NAME
    source_root.mkdir(parents=True)
    (source_root / "__init__.py").write_text("x = 1\n", encoding="utf-8")

    target_root = tmp_path / "ableton" / "Remote Scripts"
    target_root.mkdir(parents=True)

    monkeypatch.setattr("ableton_cli.installer.remote_script_source_dir", lambda: source_root)
    platform_paths = _PlatformPathsStub(candidates=[target_root])

    first = install_remote_script(dry_run=False, yes=True, platform_paths=platform_paths)
    assert first["action"] == "install"
    assert (target_root / REMOTE_SCRIPT_DIR_NAME / "__init__.py").exists()

    second = install_remote_script(dry_run=False, yes=True, platform_paths=platform_paths)
    assert second["action"] == "update"
    assert second["backup"] is not None
    assert (target_root / REMOTE_SCRIPT_DIR_NAME / "__init__.py").exists()


def test_install_remote_script_keeps_backups_outside_remote_scripts_dir(
    monkeypatch, tmp_path: Path
) -> None:
    source_root = tmp_path / "source" / REMOTE_SCRIPT_DIR_NAME
    source_root.mkdir(parents=True)
    (source_root / "__init__.py").write_text("x = 1\n", encoding="utf-8")

    user_library = tmp_path / "ableton" / "User Library"
    target_root = user_library / "Remote Scripts"
    target_root.mkdir(parents=True)

    monkeypatch.setattr("ableton_cli.installer.remote_script_source_dir", lambda: source_root)
    platform_paths = _PlatformPathsStub(candidates=[target_root])

    install_remote_script(dry_run=False, yes=True, platform_paths=platform_paths)
    (target_root / REMOTE_SCRIPT_DIR_NAME / "__init__.py").write_text("x = 0\n", encoding="utf-8")
    second = install_remote_script(dry_run=False, yes=True, platform_paths=platform_paths)

    backup = Path(second["backup"])
    assert second["backups"] == [str(backup)]
    assert backup.parent == user_library / REMOTE_SCRIPT_BACKUP_DIR_NAME
    assert backup.name.startswith(f"{REMOTE_SCRIPT_DIR_NAME}.backup-")
    assert (backup / "__init__.py").read_text(encoding="utf-8") == "x = 0\n"
    assert sorted(path.name for path in target_root.iterdir()) == [REMOTE_SCRIPT_DIR_NAME]


def test_install_remote_script_dry_run_does_not_create_backup_dir(
    monkeypatch, tmp_path: Path
) -> None:
    source_root = tmp_path / "source" / REMOTE_SCRIPT_DIR_NAME
    source_root.mkdir(parents=True)
    (source_root / "__init__.py").write_text("x = 1\n", encoding="utf-8")

    user_library = tmp_path / "ableton" / "User Library"
    target_root = user_library / "Remote Scripts"
    (target_root / REMOTE_SCRIPT_DIR_NAME).mkdir(parents=True)

    monkeypatch.setattr("ableton_cli.installer.remote_script_source_dir", lambda: source_root)
    platform_paths = _PlatformPathsStub(candidates=[target_root])

    result = install_remote_script(dry_run=True, yes=True, platform_paths=platform_paths)

    assert Path(result["backup"]).parent == user_library / REMOTE_SCRIPT_BACKUP_DIR_NAME
    assert not (user_library / REMOTE_SCRIPT_BACKUP_DIR_NAME).exists()


def test_install_remote_script_preserves_existing_remote_config(
    monkeypatch, tmp_path: Path
) -> None:
    source_root = tmp_path / "source" / REMOTE_SCRIPT_DIR_NAME
    source_root.mkdir(parents=True)
    (source_root / "__init__.py").write_text("x = 1\n", encoding="utf-8")

    target_root = tmp_path / "ableton" / "Remote Scripts"
    installed = target_root / REMOTE_SCRIPT_DIR_NAME
    installed.mkdir(parents=True)
    (installed / "remote_config.json").write_text('{"port": 8766}\n', encoding="utf-8")

    monkeypatch.setattr("ableton_cli.installer.remote_script_source_dir", lambda: source_root)
    platform_paths = _PlatformPathsStub(candidates=[target_root])

    install_remote_script(dry_run=False, yes=True, platform_paths=platform_paths)

    assert (installed / "remote_config.json").read_text(encoding="utf-8") == '{"port": 8766}\n'


def test_no_recover_without_restart_live_fails_explicitly() -> None:
    import json

    from typer.testing import CliRunner

    from ableton_cli.cli import app

    result = CliRunner().invoke(app, ["--output", "json", "install-remote-script", "--no-recover"])

    assert result.exit_code == 2
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"


def test_restart_live_dialog_wiring_forwards_the_recovery_choice(monkeypatch) -> None:
    from typer.testing import CliRunner

    from ableton_cli.cli import app
    from ableton_cli.commands import setup as setup_commands

    clicked: list[dict[str, object]] = []
    waits: list[tuple[float, float]] = []

    monkeypatch.setattr(
        setup_commands, "install_remote_script", lambda **_kwargs: {"action": "install"}
    )

    def wait_and_recover(wait_seconds, *, click, follow_up, **_kwargs):
        waits.append((wait_seconds, follow_up))
        click()
        return False

    def restart_live(**kwargs):
        kwargs["recover_dialog"]()
        return {"relaunched": True}

    monkeypatch.setattr(setup_commands, "wait_and_recover", wait_and_recover)
    monkeypatch.setattr(setup_commands, "restart_live", restart_live)
    monkeypatch.setattr(setup_commands, "click_recover", lambda **kwargs: clicked.append(kwargs))

    runner = CliRunner()
    base = ["--output", "json", "install-remote-script", "--yes", "--restart-live"]
    assert runner.invoke(app, base).exit_code == 0
    assert runner.invoke(app, [*base, "--no-recover"]).exit_code == 0

    assert clicked == [
        {"recover": True, "dismiss_ok": True},
        {"recover": False, "dismiss_ok": True},
    ]
    assert (
        waits
        == [(setup_commands.RECOVER_WAIT_SECONDS, setup_commands.RECOVER_FOLLOW_UP_SECONDS)] * 2
    )


def _installed(monkeypatch, tmp_path: Path) -> tuple[Path, _PlatformPathsStub]:
    source = tmp_path / "source" / REMOTE_SCRIPT_DIR_NAME
    source.mkdir(parents=True)
    (source / "__init__.py").write_text("new", encoding="utf-8")
    installed = tmp_path / "ableton" / "Remote Scripts" / REMOTE_SCRIPT_DIR_NAME
    installed.mkdir(parents=True)
    (installed / "__init__.py").write_text("old", encoding="utf-8")
    (installed / "remote_config.json").write_text("{}", encoding="utf-8")
    monkeypatch.setattr("ableton_cli.installer.remote_script_source_dir", lambda: source)
    return installed, _PlatformPathsStub(candidates=[installed.parent])


def test_backups_in_the_same_second_get_their_own_directory(monkeypatch, tmp_path: Path) -> None:
    _, paths = _installed(monkeypatch, tmp_path)

    class _FrozenClock:
        @staticmethod
        def now(_tz):  # noqa: ANN001, ANN205
            return datetime(2026, 1, 1)

    monkeypatch.setattr("ableton_cli.installer.datetime", _FrozenClock)
    names = [
        Path(install_remote_script(dry_run=False, yes=True, platform_paths=paths)["backup"])
        for _ in range(3)
    ]

    assert [name.name.removeprefix(names[0].name) for name in names] == ["", "-1", "-2"]
    assert all((name / "__init__.py").is_file() for name in names)


@pytest.mark.parametrize("failing", ["copytree", "copyfile"])
def test_a_failed_update_restores_the_previous_script(
    monkeypatch, tmp_path: Path, failing: str
) -> None:
    installed, paths = _installed(monkeypatch, tmp_path)

    def fail(_source, target, **_kwargs):  # noqa: ANN001, ANN003, ANN202
        if failing == "copytree":
            Path(target).mkdir()
        raise OSError("disk full")

    monkeypatch.setattr(f"ableton_cli.installer.shutil.{failing}", fail)
    with pytest.raises(AppError) as exc_info:
        install_remote_script(dry_run=False, yes=True, platform_paths=paths)

    assert exc_info.value.error_code == "REMOTE_SCRIPT_NOT_INSTALLED"
    assert "disk full" in exc_info.value.details["error"]
    assert "backup" not in exc_info.value.details

    assert (installed / "__init__.py").read_text(encoding="utf-8") == "old"
    assert (installed / "remote_config.json").is_file()


@pytest.mark.skipif(sys.platform == "win32", reason="symlinks need extra rights on Windows")
def test_a_dangling_symlink_is_backed_up_and_replaced(monkeypatch, tmp_path: Path) -> None:
    installed, paths = _installed(monkeypatch, tmp_path)
    installed.rename(tmp_path / "elsewhere")
    installed.symlink_to(tmp_path / "gone")

    result = install_remote_script(dry_run=False, yes=True, platform_paths=paths)

    assert result["action"] == "update"
    assert Path(result["backup"]).is_symlink()
    assert not installed.is_symlink()
    assert (installed / "__init__.py").read_text(encoding="utf-8") == "new"
