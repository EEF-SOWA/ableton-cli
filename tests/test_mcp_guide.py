from __future__ import annotations

import json
from typing import Any

import anyio
import pytest

from ableton_cli.mcp_server.guide import (
    DESCRIBE_TOOL_NAME,
    FIND_TOOL_NAME,
    GROUPS_GUIDE_URI,
    ROUTING_GUIDE_URI,
)
from ableton_cli.mcp_server.server import create_server, resolve_groups
from ableton_cli.mcp_server.tools import all_command_groups, build_tools


@pytest.fixture(scope="module")
def all_tools_map() -> dict[str, Any]:
    return {spec.name: spec for spec in build_tools(groups=all_command_groups())}


def test_resolve_groups_supports_all_groups_and_env() -> None:
    assert resolve_groups(None, env={}) is None
    assert resolve_groups("lom, set", env={}) == frozenset({"lom", "set"})
    assert resolve_groups(None, env={"ABLETON_CLI_MCP_GROUPS": "clip,set"}) == frozenset(
        {"clip", "set"}
    )
    all_from_flag = resolve_groups(None, all_groups=True, env={})
    all_from_env = resolve_groups(None, env={"ABLETON_CLI_MCP_GROUPS": "all"})
    assert all_from_flag is not None and "set" in all_from_flag
    assert all_from_env == all_from_flag


def test_mcp_discovery_meta_tools_resources_and_unknown_tool(
    all_tools_map: dict[str, Any],
) -> None:
    from mcp.shared.memory import create_connected_server_and_client_session

    exposed = [all_tools_map["tracks_list"], all_tools_map["live_menu_freeze"]]
    catalog = [
        all_tools_map["tracks_list"],
        all_tools_map["live_menu_freeze"],
        all_tools_map["set_automation_write"],
    ]
    server = create_server(exposed, all_tools=catalog)

    async def scenario() -> None:
        async with create_connected_server_and_client_session(server) as session:
            listed = await session.list_tools()
            by_name = {t.name: t for t in listed.tools}
            assert by_name[FIND_TOOL_NAME].annotations.readOnlyHint is True
            assert by_name[DESCRIBE_TOOL_NAME].annotations.readOnlyHint is True

            # Search finds hidden offline 'set' tool and returns automation routing advice.
            found = await session.call_tool(FIND_TOOL_NAME, {"query": "arrangement automation"})
            assert not found.isError
            payload = json.loads(found.content[0].text)
            assert any(
                m["tool"] == "set_automation_write" and m["exposed"] is False
                for m in payload["matches"]
            )
            assert any(r["topic"] == "automation_envelope" for r in payload["routes"])
            assert payload["hint"] and "set" in payload["hint"]

            # Describe works with CLI command syntax too.
            desc = await session.call_tool(DESCRIBE_TOOL_NAME, {"tool": "set automation write"})
            assert not desc.isError
            desc_payload = json.loads(desc.content[0].text)
            assert desc_payload["tool"] == "set_automation_write"
            assert desc_payload["exposed"] is False
            assert "input_schema" in desc_payload

            # Unknown tool returns clean UNKNOWN_TOOL error with discovery hint.
            missing = await session.call_tool("nonexistent_tool", {})
            assert missing.isError
            assert "UNKNOWN_TOOL" in missing.content[0].text
            assert FIND_TOOL_NAME in missing.content[0].text

            # Resources expose both routing guide and group inventory.
            resources = await session.list_resources()
            uris = {str(r.uri) for r in resources.resources}
            assert {ROUTING_GUIDE_URI, GROUPS_GUIDE_URI} <= uris

            guide_read = await session.read_resource(ROUTING_GUIDE_URI)
            assert "Ableton Live CLI & MCP Routing Guide" in guide_read.contents[0].text

            groups_read = await session.read_resource(GROUPS_GUIDE_URI)
            groups_data = json.loads(groups_read.contents[0].text)
            assert groups_data["total_tools"] == 3
            assert groups_data["exposed_tools"] == 2
            assert groups_data["groups"]["set"]["exposed"] == 0

    anyio.run(scenario)
