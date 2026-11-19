from __future__ import annotations

import typer

from ableton_cli import app_factory
from ableton_cli.app_factory import _COMMAND_MODULES, _ROOT_MODULES, module_for_argv


def test_root_table_matches_what_each_module_registers() -> None:
    found: dict[str, str] = {}
    for name in _COMMAND_MODULES:
        app = typer.Typer()
        app_factory._command_module(name).register(app)
        roots = [g.name for g in app.registered_groups]
        roots += [c.name or c.callback.__name__ for c in app.registered_commands]
        for root in roots:
            found[root] = name
    assert found == _ROOT_MODULES


def test_module_for_argv_picks_the_command_module(monkeypatch) -> None:  # noqa: ANN001
    for key in [k for k in __import__("os").environ if k.endswith("_COMPLETE")]:
        monkeypatch.delenv(key)
    assert module_for_argv(["--output", "json", "set", "inspect", "a.als"]) == "liveset"
    assert module_for_argv(["--port=8766", "scenes", "list"]) == "scenes"
    assert module_for_argv(["--verbose", "doctor"]) == "setup"
    assert module_for_argv(["view", "show", "session"]) == "lom"
    # root help, no command and unknown (plugin) commands load everything
    assert module_for_argv(["--help"]) is None
    assert module_for_argv([]) is None
    assert module_for_argv(["some-plugin", "run"]) is None
    monkeypatch.setenv("_ABLETON_CLI_COMPLETE", "zsh_complete")
    assert module_for_argv(["scenes"]) is None


def test_a_single_module_app_still_runs_its_command() -> None:
    from typer.testing import CliRunner

    app = app_factory.create_app(plugin_sources=[], argv=["live-dialog", "--help"])
    result = CliRunner().invoke(app, ["live-dialog", "--help"])
    assert result.exit_code == 0 and "status" in result.output
