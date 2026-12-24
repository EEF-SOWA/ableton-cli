"""ableton-cli-mcp: an MCP stdio server that runs ableton-cli commands as tools.

Each tool call runs the CLI as a subprocess with --output json, so tools keep the CLI's
validation, JSON envelope and exit codes. Install with the mcp extra.
"""

from __future__ import annotations

import argparse
import json
import os
import signal
import subprocess
import sys
from collections.abc import Callable, Mapping
from typing import Any

from ..errors import AppError
from .guide import (
    DESCRIBE_TOOL_NAME,
    FIND_TOOL_NAME,
    GROUPS_GUIDE_URI,
    META_TOOL_SPECS,
    ROUTING_GUIDE_URI,
    SERVER_INSTRUCTIONS,
    describe_tool,
    groups_guide_json,
    routing_guide_markdown,
    search_tools,
)
from .tools import (
    ToolSpec,
    all_command_groups,
    build_tools,
    command_argv,
    require_positive_int,
)

#: Without --timeout-ms the CLI uses its config timeout; this only bounds a hung child.
_DEFAULT_PROCESS_TIMEOUT_S = 120.0
#: After a timeout the child gets SIGINT and this long to run its cleanup before SIGKILL.
_INTERRUPT_GRACE_S = 10.0

Runner = Callable[[list[str], float], subprocess.CompletedProcess[str]]


def resolve_groups(
    groups_arg: str | None,
    *,
    all_groups: bool = False,
    env: Mapping[str, str] | None = None,
) -> frozenset[str] | None:
    """Resolve exposed command groups from --all-groups, --groups, or ABLETON_CLI_MCP_GROUPS."""
    if all_groups:
        return all_command_groups()
    raw = (
        groups_arg if groups_arg is not None else (env or os.environ).get("ABLETON_CLI_MCP_GROUPS")
    )
    if not raw or not raw.strip():
        return None
    normalized = raw.strip().lower()
    if normalized in {"all", "*"}:
        return all_command_groups()
    parsed = frozenset(part.strip() for part in raw.split(",") if part.strip())
    return parsed or None


def _run(
    argv: list[str], timeout: float, grace: float = _INTERRUPT_GRACE_S
) -> subprocess.CompletedProcess[str]:
    # Windows cannot send SIGINT to one child; Ctrl+Break reaches it in its own process group.
    windows = sys.platform == "win32"
    with subprocess.Popen(
        argv,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if windows else 0,
    ) as process:
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            # SIGINT, not SIGKILL: the CLI's finally blocks undo solo, bypass and temp tracks.
            process.send_signal(signal.CTRL_BREAK_EVENT if windows else signal.SIGINT)
            try:
                stdout, stderr = process.communicate(timeout=grace)
            except subprocess.TimeoutExpired:
                process.kill()
                stdout, stderr = process.communicate()
            raise subprocess.TimeoutExpired(argv, timeout, output=stdout, stderr=stderr) from None
    return subprocess.CompletedProcess(argv, process.returncode, stdout, stderr)


def call_tool(
    spec: ToolSpec,
    arguments: dict[str, Any],
    *,
    global_args: list[str],
    read_only: bool,
    run: Runner = _run,
) -> tuple[bool, dict[str, Any]]:
    """Run one tool; returns (ok, JSON envelope)."""
    argv = [sys.executable, "-m", "ableton_cli", "--output", "json", "--require-confirmation"]
    argv += global_args
    if read_only:
        argv.append("--read-only")
    if arguments.get("confirm") is True:
        argv.append("--yes")
    if arguments.get("dry_run") is True:
        argv.append("--dry-run")
    timeout = _DEFAULT_PROCESS_TIMEOUT_S
    try:
        if arguments.get("timeout_ms") is not None:
            timeout_ms = require_positive_int("timeout_ms", arguments["timeout_ms"])
            argv += ["--timeout-ms", str(timeout_ms)]
            timeout = timeout_ms / 1000 + 5
        argv += command_argv(spec, arguments)
    except AppError as exc:
        return False, {"ok": False, "error": exc.to_payload()}
    try:
        done = run(argv, timeout)
    except subprocess.TimeoutExpired:
        error = {"code": "TIMEOUT", "message": f"{spec.name} did not finish in {timeout:.0f} s"}
        return False, {"ok": False, "error": error}
    try:
        envelope = json.loads(done.stdout)
    except json.JSONDecodeError:
        message = (done.stderr or done.stdout)[-2000:]
        error = {"code": "CLI_OUTPUT_INVALID", "message": message, "exit_code": done.returncode}
        return False, {"ok": False, "error": error}
    return bool(envelope.get("ok")), envelope


def _format_tool_result(types: Any, ok: bool, envelope: dict[str, Any]) -> Any:
    if ok:
        text = json.dumps(envelope.get("result"))
    else:
        error = envelope.get("error") or {}
        text = f"{error.get('code')}: {error.get('message')}"
        if error.get("hint"):
            text += f" Hint: {error['hint']}"
    return types.CallToolResult(
        content=[types.TextContent(type="text", text=text)],
        structuredContent=envelope,
        isError=not ok,
    )


def create_server(
    tools: list[ToolSpec],
    *,
    all_tools: list[ToolSpec] | None = None,
    global_args: list[str] | None = None,
    read_only: bool = False,
    run: Runner = _run,
) -> Any:
    import anyio
    from mcp import types
    from mcp.server.lowlevel import Server

    server = Server("ableton-cli", instructions=SERVER_INSTRUCTIONS)
    by_name = {spec.name: spec for spec in tools}
    catalog = all_tools if all_tools is not None else tools
    exposed_names = set(by_name)

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        meta = [
            types.Tool(
                name=entry["name"],
                description=entry["description"],
                inputSchema=entry["inputSchema"],
                annotations=types.ToolAnnotations(**entry["annotations"]),
            )
            for entry in META_TOOL_SPECS
        ]
        cli = [
            types.Tool(
                name=spec.name,
                description=spec.description,
                inputSchema=spec.input_schema,
                annotations=types.ToolAnnotations(**spec.annotations),
            )
            for spec in tools
        ]
        return [*meta, *cli]

    @server.call_tool()
    async def handle(name: str, arguments: dict[str, Any]) -> types.CallToolResult:
        if name == FIND_TOOL_NAME:
            try:
                limit = require_positive_int("limit", arguments.get("limit", 12))
            except AppError as exc:
                return _format_tool_result(types, False, {"ok": False, "error": exc.to_payload()})
            result = search_tools(
                str(arguments.get("query", "")),
                all_tools=catalog,
                exposed_names=exposed_names,
                group=arguments.get("group"),
                include_hidden=bool(arguments.get("include_hidden", True)),
                limit=limit,
            )
            return _format_tool_result(types, True, {"ok": True, "result": result})
        if name == DESCRIBE_TOOL_NAME:
            ok, envelope = describe_tool(
                str(arguments.get("tool", "")),
                all_tools=catalog,
                exposed_names=exposed_names,
            )
            return _format_tool_result(types, ok, envelope)
        spec = by_name.get(name)
        if spec is None:
            envelope = {
                "ok": False,
                "error": {
                    "code": "UNKNOWN_TOOL",
                    "message": f"Unknown tool: {name!r}",
                    "hint": f"Call {FIND_TOOL_NAME} to search available Ableton tools.",
                },
            }
            return _format_tool_result(types, False, envelope)

        ok, envelope = await anyio.to_thread.run_sync(
            lambda: call_tool(
                spec,
                arguments,
                global_args=global_args or [],
                read_only=read_only,
                run=run,
            )
        )
        return _format_tool_result(types, ok, envelope)

    @server.list_resources()
    async def list_resources() -> list[types.Resource]:
        return [
            types.Resource(
                uri=ROUTING_GUIDE_URI,
                name="Ableton Live Routing Guide",
                description=(
                    "4-layer routing guide across dedicated CLI, LOM, Live menus, "
                    "and offline .als editing"
                ),
                mimeType="text/markdown",
            ),
            types.Resource(
                uri=GROUPS_GUIDE_URI,
                name="Ableton CLI Command Groups",
                description=(
                    "JSON inventory of all command groups and which ones are active in this session"
                ),
                mimeType="application/json",
            ),
        ]

    @server.read_resource()
    async def read_resource(uri: Any) -> str:
        text_uri = str(uri)
        if text_uri == ROUTING_GUIDE_URI:
            return routing_guide_markdown()
        if text_uri == GROUPS_GUIDE_URI:
            return groups_guide_json(catalog, exposed_names)
        raise ValueError(f"Unknown resource URI: {text_uri}")

    return server


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(prog="ableton-cli-mcp", description=__doc__)
    parser.add_argument(
        "--groups",
        help="Comma-separated command groups to expose (or 'all'), e.g. lom,clip,set",
    )
    parser.add_argument(
        "--all-groups",
        action="store_true",
        help="Expose every command group including offline set, audio, and remix tools",
    )
    parser.add_argument("--read-only", action="store_true", help="Expose and allow reads only")
    parser.add_argument("--host", help="Remote Script host passed to every call")
    parser.add_argument("--port", type=int, help="Remote Script port passed to every call")
    options = parser.parse_args(argv)
    try:
        import anyio
        from mcp.server.stdio import stdio_server
    except ImportError:
        sys.exit("ableton-cli-mcp needs the mcp extra: uv tool install 'ableton-cli[mcp]'")

    groups = resolve_groups(options.groups, all_groups=options.all_groups)
    global_args = []
    if options.host:
        global_args += ["--host", options.host]
    if options.port:
        global_args += ["--port", str(options.port)]
    exposed = build_tools(groups=groups, read_only=options.read_only)
    catalog = build_tools(groups=all_command_groups(), read_only=options.read_only)
    server = create_server(
        exposed,
        all_tools=catalog,
        global_args=global_args,
        read_only=options.read_only,
    )

    async def serve() -> None:
        async with stdio_server() as (read, write):
            await server.run(read, write, server.create_initialization_options())

    anyio.run(serve)
