from __future__ import annotations

import json
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from remote_script.AbletonCliRemote.live_backend import LiveBackend

runner = CliRunner()


class _Client:
    def invalidate_browser_cache(self) -> dict[str, Any]:
        return {"invalidated_keys": 2}


def test_cli_browser_rescan_reports_invalidated_keys(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("ableton_cli.commands.browser.get_client", lambda _ctx: _Client())

    res = runner.invoke(app, ["--output", "json", "browser", "rescan"])
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["command"] == "browser rescan"
    assert payload["result"]["invalidated_keys"] == 2


def test_backend_rescan_clears_cached_search_index() -> None:
    backend = LiveBackend(object())
    cache = backend.context._browser_search_index_cache
    cache["__all__"] = [{"name": "Stale Plugin"}]

    result = backend.invalidate_browser_cache()

    assert result == {"invalidated_keys": 1}
    assert cache == {}
