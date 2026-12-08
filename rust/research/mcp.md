# Research: `ableton-cli-mcp` (Phase 2)

## Primary Sources Checked
- `src/ableton_cli/mcp_server/server.py:1-293` — stdio MCP server that spawns `ableton-cli --output json --require-confirmation ...` as a subprocess per tool call, with 120s timeout + SIGINT (10s grace) before SIGKILL so CLI `finally` blocks undo temporary Live state (solo/bypass/temp tracks).
- `src/ableton_cli/mcp_server/tools.py` & `guide.py` — tool schemas, command group filtering (`--groups`, `--all-groups`, `ABLETON_CLI_MCP_GROUPS`), meta-tools (`find_tools`, `describe_tool`), and MCP resources (`routing`, `groups`).

## Recommendation
- Phase 2 (after `ableton-cli` CLI is lifted to pure Rust): implement `ableton-cli-mcp` as a second binary target in `rust/app` (`[[bin]] name = "ableton-cli-mcp"`), spawning `std::env::current_exe()` (sibling `ableton-cli` binary) instead of `sys.executable -m ableton_cli`.
- Protocol transport: either `rmcp` (official Rust MCP SDK) or a lightweight stdio JSON-RPC 2.0 loop (since `server.py` only serves `tools/list`, `tools/call`, `resources/list`, `resources/read`, and `initialize`).

## Semantic Traps
- Subprocess cancellation MUST send `SIGINT` first and wait up to 10s grace period before `SIGKILL` (`server.py:76-82`) so Live state cleanup runs.
- `ABLETON_CLI_MCP_GROUPS` supports `"all"`, `"*"`, or comma-separated group names (`server.py:55-57`).
