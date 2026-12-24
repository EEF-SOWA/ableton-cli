from __future__ import annotations

import json
import re
import subprocess
from typing import Any

import anyio
import pytest

from ableton_cli.command_registry import COMMAND_DESCRIPTORS
from ableton_cli.mcp_server.server import call_tool, create_server
from ableton_cli.mcp_server.tools import (
    DEFAULT_EXCLUDED_GROUPS,
    EXCLUDED_COMMANDS,
    build_tools,
    command_argv,
)


@pytest.fixture(scope="module")
def tools() -> dict[str, Any]:
    return {spec.name: spec for spec in build_tools(groups=frozenset(_all_groups()))}


def _all_groups() -> set[str]:
    return {d.command_name.split()[0] for d in COMMAND_DESCRIPTORS}


def test_every_public_command_has_one_tool_with_matching_annotations(tools) -> None:  # noqa: ANN001
    expected = {d.command_name for d in COMMAND_DESCRIPTORS} - EXCLUDED_COMMANDS
    assert {" ".join(spec.command) for spec in tools.values()} == expected
    side_effects = {d.command_name: d.side_effect.kind for d in COMMAND_DESCRIPTORS}
    for name, spec in tools.items():
        assert re.fullmatch(r"[a-z0-9_]{1,64}", name), name
        kind = side_effects[" ".join(spec.command)]
        assert spec.annotations["readOnlyHint"] is (kind == "read")
        assert spec.annotations["destructiveHint"] is (kind == "destructive")
        assert ("confirm" in spec.input_schema["properties"]) is (kind == "destructive")


def test_default_groups_and_read_only_filter() -> None:
    default = build_tools()
    assert not {spec.command[0] for spec in default} & DEFAULT_EXCLUDED_GROUPS
    read_only = build_tools(read_only=True)
    assert read_only and all(spec.side_effect == "read" for spec in read_only)
    assert {spec.command[0] for spec in build_tools(groups=frozenset({"lom"}))} == {"lom"}


def test_schemas_follow_click_types(tools) -> None:  # noqa: ANN001
    volume = tools["track_volume_set"].input_schema
    assert volume["properties"]["value"]["type"] == "number"
    assert "value" in volume["required"]
    lom_call = tools["lom_call"].input_schema["properties"]
    assert lom_call["args"]["type"] == "array"
    assert lom_call["track"]["type"] == "integer"
    assert tools["clip_delete"].input_schema["required"] == ["track", "clip"]


def test_argv_round_trips_through_the_real_cli(tools) -> None:  # noqa: ANN001
    from typer.testing import CliRunner

    from ableton_cli.cli import app

    cases = [
        ("lom_call", {"kind": "song", "method": "scrub_by", "args": ["-2"]}, ["args"], [-2]),
        (
            "lom_set",
            {"kind": "clip", "prop": "legato", "value": "true", "track": 0, "clip": 1},
            ["value"],
            True,
        ),
        ("track_volume_set", {"value": 0.5, "track_index": 2}, ["value"], 0.5),
    ]
    runner = CliRunner()
    for name, arguments, path, expected in cases:
        argv = ["--output", "json", "--dry-run", *command_argv(tools[name], arguments)]
        result = runner.invoke(app, argv)
        assert result.exit_code == 0, result.output
        found = json.loads(result.output)["args"]
        for key in path:
            found = found[key]
        assert found == expected, name


def _fake_run(stdout: str, code: int = 0, calls: list | None = None):  # noqa: ANN202
    def run(argv: list[str], timeout: float) -> subprocess.CompletedProcess[str]:
        if calls is not None:
            calls.append((argv, timeout))
        return subprocess.CompletedProcess(argv, code, stdout=stdout, stderr="boom")

    return run


def test_call_tool_maps_envelopes_confirmation_and_timeouts(tools) -> None:  # noqa: ANN001
    calls: list = []
    ok_envelope = json.dumps({"ok": True, "result": {"pong": True}})
    ok, envelope = call_tool(
        tools["clip_delete"],
        {"track": 0, "clip": 1, "timeout_ms": 2000},
        global_args=["--port", "9000"],
        read_only=False,
        run=_fake_run(ok_envelope, calls=calls),
    )
    argv, timeout = calls[0]
    assert ok and envelope["result"] == {"pong": True}
    assert "--require-confirmation" in argv and "--yes" not in argv
    assert argv[argv.index("--port") + 1] == "9000" and timeout == 7.0
    assert argv[-5:] == ["clip", "delete", "--", "0", "1"]

    call_tool(
        tools["clip_delete"],
        {"track": 0, "clip": 1, "confirm": True},
        global_args=[],
        read_only=True,
        run=_fake_run(ok_envelope, calls=calls),
    )
    assert "--yes" in calls[1][0] and "--read-only" in calls[1][0]

    call_tool(
        tools["live_menu_flatten"],
        {"track": 2, "confirm": True},
        global_args=[],
        read_only=False,
        run=_fake_run(ok_envelope, calls=calls),
    )
    assert "--yes" in calls[2][0]
    assert calls[2][0][-4:] == ["live-menu", "flatten", "--", "2"]

    ok, envelope = call_tool(
        tools["ping"], {}, global_args=[], read_only=False, run=_fake_run("not json", 1)
    )
    assert not ok and envelope["error"]["code"] == "CLI_OUTPUT_INVALID"

    def hang(argv: list[str], timeout: float) -> subprocess.CompletedProcess[str]:
        raise subprocess.TimeoutExpired(argv, timeout)

    ok, envelope = call_tool(tools["ping"], {}, global_args=[], read_only=False, run=hang)
    assert not ok and envelope["error"]["code"] == "TIMEOUT"


def test_mcp_session_lists_and_calls_tools(tools) -> None:  # noqa: ANN001
    from mcp.shared.memory import create_connected_server_and_client_session

    error = {
        "ok": False,
        "error": {"code": "CONFIRMATION_REQUIRED", "message": "no", "hint": "yes"},
    }
    responses = iter([json.dumps({"ok": True, "result": {"tracks": []}}), json.dumps(error)])
    server = create_server(
        [tools["tracks_list"], tools["clip_delete"]],
        run=lambda argv, timeout: subprocess.CompletedProcess(argv, 0, next(responses), ""),
    )

    async def scenario() -> None:
        async with create_connected_server_and_client_session(server) as session:
            listed = await session.list_tools()
            names = {tool.name: tool for tool in listed.tools}
            assert names["clip_delete"].annotations.destructiveHint is True
            done = await session.call_tool("tracks_list", {})
            assert not done.isError and json.loads(done.content[0].text) == {"tracks": []}
            refused = await session.call_tool("clip_delete", {"track": 0, "clip": 0})
            assert refused.isError and "Hint: yes" in refused.content[0].text

    anyio.run(scenario)


def test_real_subprocess_dry_run(tools) -> None:  # noqa: ANN001
    ok, envelope = call_tool(
        tools["lom_get"], {"kind": "song", "dry_run": True}, global_args=[], read_only=True
    )
    assert ok, envelope
    assert envelope["result"]["remote_command"] == "lom_get"


def test_command_dry_run_is_not_duplicated(tools) -> None:  # noqa: ANN001
    argv = command_argv(tools["remix_apply"], {"project": "a.als", "dry_run": True})
    assert "--dry-run" not in argv


def test_run_interrupts_a_timed_out_child_so_its_cleanup_runs() -> None:
    import subprocess
    import sys

    from ableton_cli.mcp_server.server import _run

    child = (
        "import signal, sys, time\n"
        "if sys.platform == 'win32':  # as ableton_cli.cli.main does\n"
        "    signal.signal(signal.SIGBREAK, signal.default_int_handler)\n"
        "try:\n"
        "    print('started', flush=True)\n"
        "    for _ in range(300):  # Ctrl+Break never wakes one long sleep on Windows\n"
        "        time.sleep(0.1)\n"
        "except KeyboardInterrupt:\n"
        "    pass\n"
        "finally:\n"
        "    print('cleaned', flush=True)\n"
    )
    with pytest.raises(subprocess.TimeoutExpired) as excinfo:
        _run([sys.executable, "-c", child], timeout=1.0, grace=5.0)
    assert "cleaned" in excinfo.value.output


def _call(spec, arguments):  # noqa: ANN001, ANN202
    calls: list[list[str]] = []

    def run(argv: list[str], timeout: float) -> subprocess.CompletedProcess[str]:
        calls.append(argv)
        return subprocess.CompletedProcess(argv, 0, '{"ok": true, "result": {}}', "")

    ok, envelope = call_tool(spec, arguments, global_args=[], read_only=False, run=run)
    return ok, envelope, calls


def test_destructive_tools_are_confirmed_only_by_confirm_true(tools) -> None:  # noqa: ANN001
    flatten = tools["live_menu_flatten"]
    assert "yes" not in flatten.input_schema["properties"]
    for arguments in ({"yes": True}, {"confirm": "true"}, {"confirm": 1}):
        _, _, calls = _call(flatten, {"track": 2, **arguments})
        assert "--yes" not in calls[0]
    _, _, calls = _call(flatten, {"track": 2, "dry_run": "false"})
    assert "--dry-run" not in calls[0]
    # A non-destructive command keeps its own --yes: "confirm" does not exist there.
    assert "yes" in tools["live_set_open"].input_schema["properties"]


@pytest.mark.parametrize(
    ("tool", "arguments"),
    [
        ("ping", {"timeout_ms": "2000"}),
        ("ping", {"timeout_ms": True}),
        ("ping", {"timeout_ms": 0}),
        ("ping", {"timeout_ms": 1.5}),
        ("lom_call", {"kind": "song", "method": "scrub_by", "args": "-2"}),
        ("session_capture_tracks", {"start": 4, "track_indexes": 1}),
    ],
)
def test_bad_tool_arguments_return_invalid_argument(tools, tool, arguments) -> None:  # noqa: ANN001
    ok, envelope, calls = _call(tools[tool], arguments)

    assert not ok and calls == []
    assert envelope["error"]["code"] == "INVALID_ARGUMENT"
    assert envelope["error"]["hint"]


def test_streaming_commands_are_not_tools(tools) -> None:  # noqa: ANN001
    assert "session_events" not in tools and "session_watch" not in tools


@pytest.mark.parametrize("limit", ["many", None, True, 0])
def test_find_tool_rejects_a_bad_limit(tools, limit) -> None:  # noqa: ANN001
    from mcp import types

    server = create_server(list(tools.values()))
    handler = server.request_handlers[types.CallToolRequest]

    async def find() -> Any:
        params = types.CallToolRequestParams(
            name="ableton_find_tool", arguments={"query": "freeze", "limit": limit}
        )
        return await handler(types.CallToolRequest(method="tools/call", params=params))

    result = anyio.run(find).root
    assert result.isError


def test_require_positive_int_reports_the_field() -> None:
    from ableton_cli.errors import AppError
    from ableton_cli.mcp_server.tools import require_positive_int

    assert require_positive_int("limit", 3) == 3
    with pytest.raises(AppError, match="limit must be an integer"):
        require_positive_int("limit", None)
