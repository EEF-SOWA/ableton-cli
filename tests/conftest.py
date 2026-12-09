from __future__ import annotations

import os
import pathlib

import pytest
from typer.testing import CliRunner

# The WorkBuddy sandbox brokers pathlib.Path.mkdir to the host process and
# drops exist_ok semantics: mkdir(exist_ok=True) raises EEXIST when the
# directory already exists. pytest's TempPathFactory relies on that call for
# pytest-of-<user>, so every run after the first would fail with FileExistsError.
# Restore the standard-library contract while the broker hook is active; the
# rest of the brokered filesystem policy stays in force.
if os.environ.get("CODEBUDDY_BROKERED_FS_HOOK_ENABLED") == "1":
    _brokered_path_mkdir = pathlib.Path.mkdir

    def _path_mkdir(
        self: pathlib.Path,
        mode: int = 0o777,
        parents: bool = False,
        exist_ok: bool = False,
    ) -> None:
        if exist_ok and self.is_dir():
            return
        _brokered_path_mkdir(self, mode=mode, parents=parents, exist_ok=exist_ok)

    pathlib.Path.mkdir = _path_mkdir

# The core suite describes ableton-cli itself; plugins installed in the dev
# environment must not change the command surface it snapshots. Plugin tests
# build their own app with explicit plugin sources.
os.environ["ABLETON_CLI_PLUGINS"] = "off"

from ableton_cli.cli import app  # noqa: E402


@pytest.fixture(autouse=True)
def _isolated_plugin_manifest(tmp_path, monkeypatch: pytest.MonkeyPatch) -> None:
    # The user's real plugins.toml lists the plugins they installed; tests see an empty one.
    monkeypatch.setenv("ABLETON_CLI_PLUGIN_MANIFEST", str(tmp_path / "plugins.toml"))


@pytest.fixture
def runner() -> CliRunner:
    return CliRunner()


@pytest.fixture
def cli_app():
    return app
