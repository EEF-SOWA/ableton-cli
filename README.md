# ableton-cli

`ableton-cli` controls and inspects Ableton Live from the command line. A Remote Script
inside Live receives the commands over a local socket. Humans and automation (agents,
skills, scripts) use the same commands. Every command gives stable JSON output and a fixed
exit code.

The repository has two parts:

- The CLI and MCP server, written in Rust (`rust/app`): two standalone binaries, `ableton-cli`
  and `ableton-cli-mcp`.
- The Live Remote Script `AbletonCliRemote` (`remote_script/`), written in Python. It runs on the
  Python 3.11 interpreter inside Live 12, so you do not install Python yourself.

## Prerequisites

- Ableton Live 12+ (the Remote Script uses dataclass `slots=True`, which requires the
  Python 3.11 interpreter bundled with Live 12. Live 11 ships Python 3.7 and cannot
  load this Remote Script.)
- macOS for the GUI commands (`live-set`, `live-menu`, `live-dialog`, `plugin-window`,
  `screenshot`) and the GUI fallbacks. All other commands work on any OS that runs Live.

## Install

Releases have prebuilt archives for two targets:

| Platform | `<target>` |
|---|---|
| macOS on Apple silicon (arm64) | `aarch64-apple-darwin` |
| Linux x86_64 | `x86_64-unknown-linux-gnu` |

There is no archive for Intel Macs or Windows; build from source there with
`cargo install --path rust/app` (below).

Download the archive and `SHA256SUMS.txt` from this repository's GitHub Releases page, check the
archive, then unpack it into a directory on your `PATH`:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS.txt
tar -xzf ableton-cli-vX.Y.Z-<target>.tar.gz -C ~/.local/bin
```

The macOS binaries are not signed or notarized. If you downloaded the archive with a browser, macOS
blocks them until you remove the quarantine attribute:

```bash
xattr -d com.apple.quarantine ~/.local/bin/ableton-cli ~/.local/bin/ableton-cli-mcp
```

`No such xattr` means the file was not quarantined.

The archive holds `ableton-cli` and `ableton-cli-mcp`. Keep them in the same directory: the MCP
server runs the `ableton-cli` beside it.

Or build both from a checkout with a [Rust toolchain](https://rustup.rs/) (1.92+):

```bash
cargo install --path rust/app
```

The Remote Script and the agent skill are built into `ableton-cli`, so running it needs no
checkout, Python or uv.

## Quick Setup

1. Install the Remote Script files:

```bash
ableton-cli install-remote-script --yes
```

2. In Ableton Live, open Preferences and set Control Surface to `AbletonCliRemote`.

3. Run diagnostics:

```bash
ableton-cli doctor
```

4. Check the connection:

```bash
ableton-cli ping
```

After you update the CLI, run `install-remote-script --yes` again and restart Live.
`install-remote-script --yes --restart-live` does both.

## Usage

Global options go before the subcommand:

```bash
ableton-cli --output json doctor     # correct
ableton-cli doctor --output json     # incorrect
```

`--output json` prints one envelope for every command:

```json
{
  "ok": true,
  "command": "ping",
  "args": {},
  "result": {},
  "error": null
}
```

Some commands:

```bash
ableton-cli song info
ableton-cli transport tempo set 128
ableton-cli transport play
ableton-cli tracks list
ableton-cli track volume set 0.7 --track-index 0
ableton-cli clip create 0 0 --length 4
ableton-cli clip notes add 0 0 --notes-json '[{"pitch":60,"start_time":0.0,"duration":0.5,"velocity":100,"mute":false}]'
ableton-cli device parameter set-display --track-name Bass --device-name Compressor --parameter-name Threshold -- -18
ableton-cli mixer audit
ableton-cli set inspect --path ./Song\ Project/Song.als
ableton-cli batch run --steps-file ./steps.json
```

Run `ableton-cli --help` and `ableton-cli <command> --help` for every command and flag.
[docs/reference.md](docs/reference.md) has more examples and the detailed behavior.

### Command groups

| Group | What it does |
| --- | --- |
| `song`, `transport` | Song state, tempo, scale, undo, playback, playhead, recording |
| `tracks`, `track`, `return-track`, `master`, `mixer` | Track list, volume, pan, sends, routing, meters, mixer audit |
| `clip`, `arrangement`, `scenes` | Session and arrangement clips, notes, envelopes, locators, scenes |
| `device`, `synth`, `effect` | Device chains, parameters by name or stable key, presets |
| `browser` | Search the Live browser and load devices, kits and samples |
| `session` | Capture audio from the set, watch state, stream events |
| `set` | Read and edit saved `.als` files without Live |
| `audio`, `remix` | Transient analysis, slicing, remix projects, mastering plans |
| `batch` | Run many steps in one process, with retries |
| `lom` | Read and call Live Object Model members that have no dedicated command |
| `live-set`, `live-menu`, `live-dialog`, `plugin-window`, `screenshot` | Drive Live's own window on macOS |
| `plugins` | List recorded plugins (installing is not supported) |

## Composition Workflow

For agent-driven composition, run a high-timeout preflight before mutating the set:

```bash
ableton-cli --timeout-ms 15000 --output json wait-ready
ableton-cli --timeout-ms 15000 --output json doctor
ableton-cli --timeout-ms 15000 --output json tracks list
```

Discover browser targets before loading instruments or kits. Browser catalogs vary by Live version,
packs, locale, and user library state, so do not assume a fixed Drum Rack or kit URI exists:

```bash
ableton-cli --timeout-ms 15000 --output json browser categories all
ableton-cli --timeout-ms 15000 --output json browser search "Drum Rack" --path drums --item-type loadable --limit 10
ableton-cli --timeout-ms 15000 --output json browser search "Kit" --path drums --item-type loadable --limit 10
ableton-cli --timeout-ms 15000 --output json browser search "Operator" --path instruments --item-type loadable --limit 10
```

Choose exact `uri` or `path` values from those results, then pass them explicitly:

```bash
ableton-cli --timeout-ms 15000 --output json browser load-drum-kit 0 <rack-uri-from-search> --kit-uri <kit-uri-from-search>
ableton-cli --timeout-ms 15000 --output json browser load 1 <synth-uri-or-path-from-search>
```

## When the Live API cannot do it

Some operations have no Live API method. These commands use a different path:

- On macOS, `song new`, `song save --path`, `song export audio`, `mixer cue-routing`,
  and `clip groove clear` operate Live's own menus and dialogs. Pass global
  `--headless` to stop this. The command then fails with `not_supported_by_live_api`.
- `scenes move` and `clip file replace` rebuild the scene or clip in the Remote Script, in
  one undo step.
- Other API gaps fail with `error.details.reason=not_supported_by_live_api`. Commands that
  have no implementation fail with `NOT_IMPLEMENTED`.

[docs/reference.md](docs/reference.md#unsupported-by-api-behavior) gives the rules for each
command. [docs/computer-use/README.md](docs/computer-use/README.md) lists the steps that
need the Live GUI.

## Protocol

The CLI sends JSONL over local TCP to the Remote Script, at `127.0.0.1:8765` by default.
Each line is one request, and responses come back in request order. The CLI and the Remote
Script must use the same protocol version: after an update, run
`ableton-cli install-remote-script --yes`. The request and response formats, idempotency
keys and event subscriptions are in [docs/reference.md](docs/reference.md#protocol).

## Security Model

- By default the Remote Script listens on 127.0.0.1 only (local loopback), port 8765, with
  no authentication: any process on the same machine can issue commands.
- Do not expose, forward, or bind the port to untrusted networks.
- An optional `auth_token` is a shared-secret check, not a security boundary.
- Treat write and destructive commands as equivalent to direct user operation in Ableton Live.
- Prefer `--read-only` for inspection and agent preflight.
- Use `--plan` or `--dry-run` to inspect the side effect and target payload before dispatch.
- To make automation stop before destructive commands, use `--require-confirmation --yes`.

Host, port and token settings, and Remote Script backups, are in
[docs/reference.md](docs/reference.md#security-model).

## Exit Codes

- `0` success
- `2` invalid arguments
- `3` invalid config
- `10` Ableton not connected
- `11` Remote Script not installed/detected
- `12` timeout
- `13` protocol mismatch
- `20` execution failure
- `99` internal error

## MCP Server

`ableton-cli-mcp` exposes every public command as an MCP tool over stdio. It is installed
with the CLI. Register it:

```bash
codex mcp add ableton -- ableton-cli-mcp
claude mcp add ableton -- ableton-cli-mcp
```

Destructive tools run only with `confirm: true`, and `ableton-cli-mcp --read-only` exposes reads only. See [docs/mcp.md](docs/mcp.md).

## Skills Integration

Use these steps to enable the `ableton-cli` skill for agent workflows:

1. Complete Quick Setup and check the connection with `ableton-cli ping`.
2. Install the skill:

```bash
ableton-cli install-skill --yes
ableton-cli install-skill --target claude --yes
ableton-cli install-skill --target cursor --yes
```

3. Read the install notes in `docs/skills/install.md`.
4. Run agent automation using `ableton-cli ...` commands.

Inside this repository, Cursor needs no install step. The repository includes
`.cursor/rules/*.mdc` and `.cursor/skills/ableton-cli/SKILL.md`, and Cursor reads them
when it opens the project. `install-skill --target cursor` copies the same SKILL file to
`~/.cursor/skills/`, so other workspaces find it too.

Skill-oriented references:

- Primary skill spec: `skills/ableton-cli/SKILL.md`
- Stable action mappings: `docs/skills/skill-actions.md`
- JSON output examples: `docs/skills/examples/*.json`

All skill command examples assume the `ableton-cli ...` form.

## Plugins

The CLI does not support dynamic Python plugins. `plugins install`, `update` and `uninstall` fail
with `NOT_IMPLEMENTED`. See [docs/reference.md](docs/reference.md#plugins).

## Documentation

- [docs/reference.md](docs/reference.md): command notes, global options, protocol, batch,
  offline `.als` editing, plugins, completion and man page.
- [docs/live-api-coverage.md](docs/live-api-coverage.md): which Live API members the CLI covers.
- [docs/mastering.md](docs/mastering.md) and [docs/remix/workflow.md](docs/remix/workflow.md):
  mastering and remix workflows.
- [docs/computer-use/README.md](docs/computer-use/README.md): steps that need the Live GUI.
- [docs/mcp.md](docs/mcp.md): MCP server.
- [rust/MAP.md](rust/MAP.md): how the Rust CLI was built and where each part lives.

## Contributing

Development workflows (local checks, quality gates, and merge criteria) are documented in
`CONTRIBUTING.md`.

## Troubleshooting

1. Run `ableton-cli doctor`.
2. Check that Ableton is running and `AbletonCliRemote` is selected as Control Surface.
3. Check host/port (`127.0.0.1:8765` by default).
4. Try a longer timeout: `--timeout-ms 30000`.
5. If `doctor` fails `remote_script_version` or the protocol mismatches, the Remote Script
   running in Live is from a different release than this CLI:
   run `ableton-cli install-remote-script --yes`, restart Ableton Live, and re-select
   `AbletonCliRemote` as Control Surface. Use `--protocol-version <n>` or
   `ableton-cli config set protocol_version <n>` only to talk to a deliberately pinned
   Remote Script version.

### `AbletonCliRemote` not shown in Control Surface list

1. Reinstall the script files: `ableton-cli install-remote-script --yes`.
2. Restart Ableton Live completely.
3. Run `ableton-cli --output json doctor` and check:
   - `remote_script_files`
   - `remote_script_entrypoint`
4. Verify installed paths under:
   - `~/Music/Ableton/User Library/Remote Scripts/AbletonCliRemote`
   - `~/Documents/Ableton/User Library/Remote Scripts/AbletonCliRemote`

### Remote Script update not taking effect immediately

If behavior still looks old after `install-remote-script --yes` (for example, unchanged command errors):

1. In Ableton Live Preferences, set Control Surface to `None`.
2. Set it back to `AbletonCliRemote`.
3. Re-run `ableton-cli --output json ping` and `ableton-cli --output json doctor`.
4. If unchanged, restart Ableton Live and retry.
