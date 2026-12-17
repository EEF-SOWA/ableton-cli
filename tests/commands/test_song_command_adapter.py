from __future__ import annotations

import json
from types import SimpleNamespace

from ableton_cli.errors import AppError, ErrorCode, ExitCode


def test_song_run_client_command_spec_dispatches_method(monkeypatch) -> None:
    from ableton_cli.commands import song

    captured: dict[str, object] = {}

    class _Client:
        def song_new(self):  # noqa: ANN201
            return {"created": True}

    def _get_client(_ctx):  # noqa: ANN202
        return _Client()

    def _execute_command(_ctx, *, command, args, action, human_formatter=None):  # noqa: ANN202
        del human_formatter
        captured["command"] = command
        captured["args"] = args
        captured["result"] = action()

    monkeypatch.setattr(song, "get_client", _get_client)
    monkeypatch.setattr(song, "execute_command", _execute_command)

    song.run_client_command_spec(
        ctx=object(),
        spec=song.SongCommandSpec(
            command_name="song new",
            client_method="song_new",
        ),
        args={},
    )

    assert captured["command"] == "song new"
    assert captured["args"] == {}
    assert captured["result"] == {"created": True}


class _UnsupportedClient:
    """Raises what the Remote Script returns when Live's API lacks the song method."""

    def __init__(self, reason: str = "not_supported_by_live_api") -> None:
        self.reason = reason
        self.closed = False
        self.transport = SimpleNamespace(close=lambda: setattr(self, "closed", True))

    def _fail(self, **_kwargs: object) -> dict[str, object]:
        raise AppError(
            error_code=ErrorCode.INVALID_ARGUMENT,
            message="Song save API is not available in Live API",
            hint="Save the Set manually from Ableton Live.",
            exit_code=ExitCode.INVALID_ARGUMENT,
            details={"reason": self.reason},
        )

    song_new = song_save = song_export_audio = _fail


def _gui_stubs(monkeypatch, client: _UnsupportedClient) -> list[tuple[str, object]]:  # noqa: ANN001
    from ableton_cli.commands import song

    calls: list[tuple[str, object]] = []
    monkeypatch.setattr(song, "sys", SimpleNamespace(platform="darwin"))
    monkeypatch.setattr(song, "get_client", lambda _ctx: client)
    monkeypatch.setattr(
        song,
        "new_set",
        lambda **_kw: calls.append(("new", None)) or {"created": True, "via": "gui"},
    )
    monkeypatch.setattr(
        song,
        "save_set_as",
        lambda path: calls.append(("save", path)) or {"saved": True, "path": path, "via": "gui"},
    )
    monkeypatch.setattr(
        song,
        "export_audio",
        lambda path, **_kw: (
            calls.append(("export", path))
            or {"exported": True, "path": path, "files": [path], "via": "gui"}
        ),
    )
    return calls


def test_song_commands_fall_back_to_the_gui_only_when_live_lacks_the_api(
    runner, cli_app, monkeypatch
) -> None:  # noqa: ANN001
    client = _UnsupportedClient()
    calls = _gui_stubs(monkeypatch, client)
    saved = runner.invoke(cli_app, ["--output", "json", "song", "save", "--path", "/tmp/a.als"])
    exported = runner.invoke(
        cli_app, ["--output", "json", "song", "export", "audio", "--path", "/tmp/a.wav"]
    )
    created = runner.invoke(cli_app, ["--output", "json", "song", "new"])
    assert [saved.exit_code, exported.exit_code, created.exit_code] == [0, 0, 0]
    assert json.loads(saved.stdout)["result"] == {"saved": True, "path": "/tmp/a.als", "via": "gui"}
    assert json.loads(exported.stdout)["result"]["files"] == ["/tmp/a.wav"]
    assert json.loads(created.stdout)["result"] == {"created": True, "via": "gui"}
    assert calls == [("save", "/tmp/a.als"), ("export", "/tmp/a.wav"), ("new", None)]
    assert client.closed

    calls = _gui_stubs(monkeypatch, _UnsupportedClient(reason="something_else"))
    failed = runner.invoke(cli_app, ["--output", "json", "song", "save", "--path", "/tmp/a.als"])
    assert failed.exit_code == 2
    assert calls == []


def test_song_commands_keep_the_api_error_in_headless_mode(runner, cli_app, monkeypatch) -> None:  # noqa: ANN001
    calls = _gui_stubs(monkeypatch, _UnsupportedClient())
    result = runner.invoke(
        cli_app, ["--headless", "--output", "json", "song", "save", "--path", "/tmp/a.als"]
    )
    assert result.exit_code == 2
    assert json.loads(result.stdout)["error"]["details"]["reason"] == "not_supported_by_live_api"
    assert calls == []
