from __future__ import annotations

import logging
import sys
from collections.abc import Iterator
from pathlib import Path

import pytest

from ableton_cli.config import resolve_settings, update_config_value
from ableton_cli.errors import AppError
from ableton_cli.logging_setup import configure_logging

posix_only = pytest.mark.skipif(sys.platform == "win32", reason="POSIX file modes and symlinks")


@pytest.fixture(autouse=True)
def _restore_logger() -> Iterator[None]:
    yield
    configure_logging(verbose=False, quiet=False, log_file=None)


@pytest.mark.parametrize(
    "content",
    [
        b'log_level = "LOUD"\n',
        b"port = true\n",
        b'auth_token = ""\n',
        b'auth_token = "  "\n',
        b'host = "\xe9"\n',
    ],
)
def test_bad_config_files_are_config_invalid(tmp_path: Path, content: bytes) -> None:
    path = tmp_path / "config.toml"
    path.write_bytes(content)

    with pytest.raises(AppError) as exc_info:
        resolve_settings(config_path=path)

    assert exc_info.value.error_code == "CONFIG_INVALID"


@posix_only
def test_a_config_with_a_token_is_private_and_keeps_its_symlink(tmp_path: Path) -> None:
    real = tmp_path / "real.toml"
    real.write_text("port = 9000\n", encoding="utf-8")
    real.chmod(0o644)
    link = tmp_path / "config.toml"
    link.symlink_to(real)

    update_config_value(link, key="timeout_ms", value=9000)
    assert real.stat().st_mode & 0o777 == 0o644
    update_config_value(link, key="auth_token", value="secret")

    assert link.is_symlink()
    assert real.stat().st_mode & 0o777 == 0o600
    assert resolve_settings(config_path=link).auth_token == "secret"
    assert sorted(item.name for item in tmp_path.iterdir()) == ["config.toml", "real.toml"]


def test_a_failed_config_write_keeps_the_old_file(tmp_path: Path, monkeypatch) -> None:  # noqa: ANN001
    path = tmp_path / "config.toml"
    path.write_text("port = 9000\n", encoding="utf-8")

    def fail(*_args: object) -> None:
        raise OSError("disk full")

    monkeypatch.setattr("ableton_cli.config.os.replace", fail)
    with pytest.raises(AppError) as exc_info:
        update_config_value(path, key="port", value=9001)

    assert exc_info.value.error_code == "CONFIG_INVALID"
    assert path.read_text(encoding="utf-8") == "port = 9000\n"
    assert list(tmp_path.iterdir()) == [path]


@pytest.mark.parametrize(
    ("verbose", "quiet", "expected"),
    [(False, False, logging.WARNING), (True, False, logging.DEBUG), (False, True, logging.ERROR)],
)
def test_log_level_applies_unless_verbose_or_quiet(verbose, quiet, expected) -> None:  # noqa: ANN001
    configure_logging(verbose=verbose, quiet=quiet, log_file=None, log_level="warning")

    assert logging.getLogger("ableton_cli").handlers[0].level == expected


def test_log_file_parent_is_created_and_the_old_handler_closed(tmp_path: Path) -> None:
    path = tmp_path / "logs" / "cli.log"
    configure_logging(verbose=False, quiet=True, log_file=str(path))
    file_handler = logging.getLogger("ableton_cli").handlers[1]
    assert path.is_file()

    configure_logging(verbose=False, quiet=True, log_file=None)

    assert file_handler.stream is None
    assert len(logging.getLogger("ableton_cli").handlers) == 1


def test_bad_log_settings_are_config_invalid(tmp_path: Path) -> None:
    blocker = tmp_path / "file"
    blocker.touch()
    for options in (
        {"log_file": str(blocker / "cli.log")},
        {"log_file": str(tmp_path)},
    ):
        with pytest.raises(AppError) as exc_info:
            configure_logging(verbose=False, quiet=False, **options)
        assert exc_info.value.error_code == "CONFIG_INVALID"


@pytest.mark.parametrize("name", ["AUTH_TOKEN", "LOG_LEVEL"])
def test_an_empty_environment_variable_means_unset(tmp_path: Path, monkeypatch, name) -> None:  # noqa: ANN001
    path = tmp_path / "config.toml"
    path.write_text('auth_token = "from-file"\nlog_level = "ERROR"\n', encoding="utf-8")
    monkeypatch.setenv(f"ABLETON_CLI_{name}", "")

    settings = resolve_settings(config_path=path)

    assert (settings.auth_token, settings.log_level) == ("from-file", "ERROR")


def test_config_show_works_with_an_empty_auth_token_variable(
    runner, cli_app, tmp_path: Path, monkeypatch
) -> None:  # noqa: ANN001
    monkeypatch.setenv("ABLETON_CLI_AUTH_TOKEN", "")

    result = runner.invoke(
        cli_app, ["--config", str(tmp_path / "c.toml"), "--output", "json", "config", "show"]
    )

    assert result.exit_code == 0, result.output


@pytest.mark.parametrize("line", ['auth_token = ""', 'log_level = "LOUD"'])
def test_the_hint_names_the_config_file_to_edit(tmp_path: Path, line: str) -> None:
    path = tmp_path / "config.toml"
    path.write_text(line + "\n", encoding="utf-8")

    with pytest.raises(AppError) as exc_info:
        resolve_settings(config_path=path)

    assert str(path) in exc_info.value.hint
