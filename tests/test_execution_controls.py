from __future__ import annotations

import json
from types import SimpleNamespace

import pytest
import typer

from ableton_cli.config import Settings
from ableton_cli.errors import AppError
from ableton_cli.output import OutputMode
from ableton_cli.runtime import RuntimeContext, enforce_read_only, execute_command


def test_require_confirmation_blocks_destructive_command_before_dispatch(
    runner, cli_app, monkeypatch
) -> None:
    from ableton_cli.commands import song

    called = False

    class _ClientStub:
        def song_undo(self):  # noqa: ANN201
            nonlocal called
            called = True
            return {"undone": True}

    monkeypatch.setattr(song, "get_client", lambda _ctx: _ClientStub())

    result = runner.invoke(
        cli_app,
        ["--require-confirmation", "--output", "json", "song", "undo"],
    )

    assert result.exit_code == 20
    assert called is False
    payload = json.loads(result.stdout)
    assert payload["ok"] is False
    assert payload["error"]["code"] == "CONFIRMATION_REQUIRED"
    assert payload["error"]["details"]["side_effect"]["kind"] == "destructive"


def test_require_confirmation_allows_destructive_command_with_yes(
    runner, cli_app, monkeypatch
) -> None:
    from ableton_cli.commands import song

    class _ClientStub:
        def song_undo(self):  # noqa: ANN201
            return {"undone": True}

    monkeypatch.setattr(song, "get_client", lambda _ctx: _ClientStub())

    result = runner.invoke(
        cli_app,
        ["--require-confirmation", "--yes", "--output", "json", "song", "undo"],
    )

    assert result.exit_code == 0
    payload = json.loads(result.stdout)
    assert payload["ok"] is True
    assert payload["result"] == {"undone": True}


def test_plan_outputs_side_effect_metadata_without_dispatch(runner, cli_app, monkeypatch) -> None:
    from ableton_cli.commands import song

    called = False

    class _ClientStub:
        def song_undo(self):  # noqa: ANN201
            nonlocal called
            called = True
            return {"undone": True}

    monkeypatch.setattr(song, "get_client", lambda _ctx: _ClientStub())

    result = runner.invoke(cli_app, ["--plan", "--output", "json", "song", "undo"])

    assert result.exit_code == 0
    assert called is False
    payload = json.loads(result.stdout)
    assert payload["ok"] is True
    assert payload["command"] == "song undo"
    assert payload["result"]["will_dispatch"] is False
    assert payload["result"]["side_effect"]["kind"] == "destructive"
    assert payload["result"]["requires_confirmation"] is True


def test_global_dry_run_outputs_write_plan_without_dispatch(runner, cli_app, monkeypatch) -> None:
    from ableton_cli.commands import transport

    called = False

    class _ClientStub:
        def transport_tempo_set(self, bpm: float):  # noqa: ANN201
            nonlocal called
            called = True
            return {"tempo": bpm}

    monkeypatch.setattr(transport, "get_client", lambda _ctx: _ClientStub())

    result = runner.invoke(
        cli_app,
        ["--dry-run", "--output", "json", "transport", "tempo", "set", "128"],
    )

    assert result.exit_code == 0
    assert called is False
    payload = json.loads(result.stdout)
    assert payload["ok"] is True
    assert payload["result"]["dry_run"] is True
    assert payload["result"]["side_effect"]["kind"] == "write"


def test_plan_applies_to_batch_stream_without_reading_stdin(runner, cli_app, monkeypatch) -> None:
    from ableton_cli.commands import batch

    called = False

    class _ClientStub:
        def execute_remote_command(self, name, args):  # noqa: ANN001, ANN201
            nonlocal called
            called = True
            return {"name": name, "args": args}

    monkeypatch.setattr(batch, "get_client", lambda _ctx: _ClientStub())

    result = runner.invoke(cli_app, ["--plan", "--output", "json", "batch", "stream"])

    assert result.exit_code == 0
    assert called is False
    payload = json.loads(result.stdout)
    assert payload["command"] == "batch stream"
    assert payload["result"]["side_effect"]["kind"] == "destructive"


READ_ONLY_BLOCKED = [
    ["live-set", "open", "song.als"],
    ["live-dialog", "recover"],
    ["screenshot"],
    ["plugin-window", "open", "--track-index", "0", "--device-index", "0"],
    ["audio", "analyze", "--project", "p"],
    ["remix", "set-target", "--project", "p", "--bpm", "120"],
]


@pytest.mark.parametrize("command", READ_ONLY_BLOCKED, ids=lambda item: " ".join(item[:2]))
def test_read_only_blocks_commands_that_write_without_the_client(runner, cli_app, command) -> None:
    result = runner.invoke(cli_app, ["--read-only", "--output", "json", *command])

    assert result.exit_code == 20, result.output
    assert json.loads(result.stdout)["error"]["code"] == "READ_ONLY_VIOLATION"


def _runtime(**overrides) -> RuntimeContext:  # noqa: ANN003
    values = {"platform_paths": None, "output_mode": OutputMode.JSON, "quiet": False}
    return RuntimeContext(settings=Settings(), no_color=False, **{**values, **overrides})


@pytest.mark.parametrize(
    ("command", "args", "blocked"),
    [
        ("remix apply", {"dry_run": False}, True),
        ("remix apply", {"dry_run": "true"}, True),
        ("remix apply", {"dry_run": True}, False),
        ("song build", {"plan": True}, False),
        ("song build", {"plan": False}, True),
        ("tracks list", {}, False),
        ("remix inspect", {}, False),
        ("remix mastering qa", {}, False),
        ("session events", {}, False),
        ("batch run", {}, False),
        ("batch stream", {}, False),
    ],
)
def test_read_only_exempts_reads_local_previews_and_batch(command, args, blocked) -> None:
    runtime = _runtime(read_only=True)
    if not blocked:
        enforce_read_only(runtime, command, args)
        return
    with pytest.raises(AppError) as exc_info:
        enforce_read_only(runtime, command, args)
    assert exc_info.value.error_code == "READ_ONLY_VIOLATION"


def test_remix_qa_runs_in_read_only_mode(runner, cli_app, tmp_path) -> None:
    project = tmp_path / "project"
    source = tmp_path / "song.wav"
    source.touch()
    created = runner.invoke(
        cli_app, ["remix", "init", "--source", str(source), "--project", str(project)]
    )
    assert created.exit_code == 0, created.output

    result = runner.invoke(
        cli_app,
        ["--read-only", "--output", "json", "remix", "qa", "--project", str(project)],
    )

    assert result.exit_code == 0, result.output
    assert json.loads(result.stdout)["command"] == "remix qa"


def test_session_events_plan_reports_a_read(runner, cli_app) -> None:
    result = runner.invoke(cli_app, ["--plan", "--output", "json", "session", "events"])

    assert json.loads(result.stdout)["result"]["side_effect"]["kind"] == "read"


def test_read_only_batch_still_checks_each_step(runner, cli_app) -> None:
    steps = json.dumps({"steps": [{"name": "song_undo"}]})
    result = runner.invoke(
        cli_app, ["--read-only", "--output", "json", "batch", "run", "--steps-json", steps]
    )

    assert result.exit_code == 20
    assert json.loads(result.stdout)["error"]["code"] == "READ_ONLY_VIOLATION"


def test_execute_command_closes_the_client_connection() -> None:
    closed = []
    runtime = _runtime()
    runtime._client = SimpleNamespace(  # noqa: SLF001
        transport=SimpleNamespace(close=lambda: closed.append(True))
    )

    with pytest.raises(typer.Exit):
        execute_command(
            SimpleNamespace(obj=runtime), command="ping", args={}, action=lambda: {"pong": True}
        )

    assert closed == [True]


def test_batch_stream_closes_the_client_connection(runner, cli_app, monkeypatch) -> None:
    from ableton_cli.commands import batch

    closed = []
    client = SimpleNamespace(transport=SimpleNamespace(close=lambda: closed.append(True)))
    monkeypatch.setattr(batch, "get_client", lambda _ctx: client)

    result = runner.invoke(cli_app, ["batch", "stream"], input="")

    assert result.exit_code == 0
    assert closed == [True]


@pytest.mark.parametrize(
    "payload",
    [
        {"steps": [{"name": "x", "retry": {"max_attempts": True}}]},
        {"steps": [{"name": "x", "retry": {"backoff_ms": True}}]},
        {"steps": [{"name": "x"}], "preflight": {"protocol_version": True}},
        {"steps": [{"name": "x"}], "preflight": {"protocol_version": 0}},
    ],
)
def test_batch_rejects_booleans_and_bad_protocol_versions(runner, cli_app, payload) -> None:
    result = runner.invoke(
        cli_app, ["--output", "json", "batch", "run", "--steps-json", json.dumps(payload)]
    )

    assert result.exit_code == 2
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"


@pytest.mark.parametrize(
    "command",
    [
        ["batch", "run", "--steps-file"],
        ["session", "diff", "--to", "x.json", "--from"],
        ["clip", "notes", "add", "0", "0", "--notes-file"],
        ["clip", "melody", "set", "0", "0", "--file"],
        ["clip", "notes", "apply-groove", "0", "0", "--groove-file"],
    ],
    ids=lambda item: " ".join(item[:3]),
)
def test_non_utf8_input_files_are_invalid_arguments(runner, cli_app, tmp_path, command) -> None:
    path = tmp_path / "latin1.json"
    path.write_bytes(b'{"name": "\xe9"}')

    result = runner.invoke(cli_app, ["--output", "json", *command, str(path)])

    assert result.exit_code == 2, result.output
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"
