"""ableton-cli-mcp: an MCP stdio server that runs ableton-cli commands as tools.

Each tool call runs the CLI as a subprocess with --output json, so tools keep the CLI's
validation, JSON envelope and exit codes. Install with the mcp extra.
"""

from __future__ import annotations

import argparse
import json
import signal
import subprocess
import sys
from collections.abc import Callable
from typing import Any

from .tools import ToolSpec, build_tools, command_argv

#: Without --timeout-ms the CLI uses its config timeout; this only bounds a hung child.
_DEFAULT_PROCESS_TIMEOUT_S = 120.0
#: After a timeout the child gets SIGINT and this long to run its cleanup before SIGKILL.
_INTERRUPT_GRACE_S = 10.0

Runner = Callable[[list[str], float], subprocess.CompletedProcess[str]]


def _run(
    argv: list[str], timeout: float, grace: float = _INTERRUPT_GRACE_S
) -> subprocess.CompletedProcess[str]:
    with subprocess.Popen(
        argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    ) as process:
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            # SIGINT, not SIGKILL: the CLI's finally blocks undo solo, bypass and temp tracks.
            process.send_signal(signal.SIGINT)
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
    if arguments.get("confirm"):
        argv.append("--yes")
    if arguments.get("dry_run"):
        argv.append("--dry-run")
    timeout = _DEFAULT_PROCESS_TIMEOUT_S
    if arguments.get("timeout_ms"):
        argv += ["--timeout-ms", str(arguments["timeout_ms"])]
        timeout = arguments["timeout_ms"] / 1000 + 5
    argv += command_argv(spec, arguments)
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


def create_server(
    tools: list[ToolSpec],
    *,
    global_args: list[str] | None = None,
    read_only: bool = False,
    run: Runner = _run,
) -> Any:
    import anyio
    from mcp import types
    from mcp.server.lowlevel import Server

    server = Server("ableton-cli")
    by_name = {spec.name: spec for spec in tools}

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [
            types.Tool(
                name=spec.name,
                description=spec.description,
                inputSchema=spec.input_schema,
                annotations=types.ToolAnnotations(**spec.annotations),
            )
            for spec in tools
        ]

    @server.call_tool()
    async def handle(name: str, arguments: dict[str, Any]) -> types.CallToolResult:
        ok, envelope = await anyio.to_thread.run_sync(
            lambda: call_tool(
                by_name[name],
                arguments,
                global_args=global_args or [],
                read_only=read_only,
                run=run,
            )
        )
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

    return server


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(prog="ableton-cli-mcp", description=__doc__)
    parser.add_argument("--groups", help="Comma-separated command groups to expose, e.g. lom,clip")
    parser.add_argument("--read-only", action="store_true", help="Expose and allow reads only")
    parser.add_argument("--host", help="Remote Script host passed to every call")
    parser.add_argument("--port", type=int, help="Remote Script port passed to every call")
    options = parser.parse_args(argv)
    try:
        import anyio
        from mcp.server.stdio import stdio_server
    except ImportError:
        sys.exit("ableton-cli-mcp needs the mcp extra: uv tool install 'ableton-cli[mcp]'")

    groups = frozenset(options.groups.split(",")) if options.groups else None
    global_args = []
    if options.host:
        global_args += ["--host", options.host]
    if options.port:
        global_args += ["--port", str(options.port)]
    server = create_server(
        build_tools(groups=groups, read_only=options.read_only),
        global_args=global_args,
        read_only=options.read_only,
    )

    async def serve() -> None:
        async with stdio_server() as (read, write):
            await server.run(read, write, server.create_initialization_options())

    anyio.run(serve)
