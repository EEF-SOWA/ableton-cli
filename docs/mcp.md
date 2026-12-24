# MCP server

`ableton-cli-mcp` is a stdio MCP server that exposes ableton-cli commands as tools. Each tool
call runs the CLI as a subprocess with `--output json`, so tools keep the CLI's validation,
JSON envelope, error codes and exit codes.

## Install

Install the CLI as described in the [README](../README.md#install): release archives and
`cargo install --path rust/app` both include `ableton-cli-mcp`. Then register it:

    codex mcp add ableton -- ableton-cli-mcp
    claude mcp add ableton -- ableton-cli-mcp

`ableton-cli-mcp` runs the `ableton-cli` in its own directory, so keep the two together.

The Remote Script must be installed and Live running, as for the CLI.

## Tools

Every public command becomes one tool. The tool name is the command name with spaces and
dashes replaced by underscores: `clip notes add` becomes `clip_notes_add`, and `lom get` becomes
`lom_get`. Tool properties are the command's argument and option names, such as `track`,
`clip` or `track_index`. Every tool also accepts `timeout_ms` and `dry_run`.

`lom set` values and `lom call` or `lom query` arguments are strings parsed as JSON, as on the
command line: pass `"true"`, `"120.5"` or `"[1, 2]"`.

Shell setup, plugin management and streaming commands are not exposed (`completion`,
`config init`, `config set`, `install-remote-script`, `install-skill`, `plugins install`,
`plugins sync`, `plugins uninstall`, `plugins update`, `batch stream`,
`session events`, `session watch`).

The offline groups `audio`, `config`, `plugins`, `remix` and `set` are off by default to keep
the tool list short. `--groups lom,clip,tracks` (or `ABLETON_CLI_MCP_GROUPS=lom,clip,set`)
exposes only the listed command groups, and `--all-groups` (or `ABLETON_CLI_MCP_GROUPS=all`)
exposes every group including offline `.als` editing (`set_*`).

## AI Discovery & Routing

Every MCP session exposes two built-in read-only meta-tools and two MCP resources, plus server
`instructions` describing the 4-layer Ableton routing hierarchy (dedicated commands → `lom_*` →
`live_menu_*` / `live_set_*` → offline `set_*`):

- `ableton_find_tool(query, group?, include_hidden?, limit?)`: searches every CLI tool and
  curated Ableton intent routes (such as freeze/unfreeze/flatten, arrangement vs. session
  automation, export/capture, sidechain, VST/AU loading, and LOM introspection). Returns matching
  tools, whether each is exposed in the current session, and workflow guidance.
- `ableton_describe_tool(tool)`: returns the full JSON input schema, side-effect level, exposure
  status, and CLI equivalent for any tool by MCP name or CLI command string.
- Resource `ableton://guide/routing` (`text/markdown`): full 4-layer routing and safety guide.
- Resource `ableton://guide/groups` (`application/json`): command group inventory and exposure
  counts for the active session.

## Safety

- Tool annotations come from each command's declared side effect: reads get `readOnlyHint`,
  destructive commands get `destructiveHint`.
- Every call runs with `--require-confirmation`. Destructive tools have a `confirm` property and
  run only when it is `true`. Otherwise the call returns the CLI's confirmation error.
- `ableton-cli-mcp --read-only` lists only read tools and passes `--read-only` to every call.
- Host and port come from the server's `--host` and `--port` flags or the CLI config file. They are
  never tool arguments.

## Results

- Success returns the command's `result` as JSON text, and the whole envelope as structured
  content.
- Failure returns an error result with the text `CODE: message Hint: hint` and the envelope as
  structured content. `TIMEOUT` means the CLI process did not finish within `timeout_ms` plus 5 s
  (120 s without it). `CLI_OUTPUT_INVALID` carries the end of the CLI's output when it printed no
  JSON envelope.
