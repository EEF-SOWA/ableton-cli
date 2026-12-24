"""MCP tool definitions generated from the CLI: one tool per public command.

The Typer/click tree gives each tool's input schema and the command registry gives its side
effect, so a new CLI command becomes a tool without code here.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from typing import Any

import click
from typer.main import get_command

from ..command_registry import COMMAND_DESCRIPTORS
from ..errors import AppError, ErrorCode, ExitCode

#: Shell setup, plugin management and streaming commands make no sense as tool calls.
EXCLUDED_COMMANDS = frozenset(
    {
        "batch stream",
        "completion",
        "config init",
        "config set",
        "install-remote-script",
        "install-skill",
        "plugins install",
        "plugins sync",
        "plugins uninstall",
        "plugins update",
        "session events",
        "session watch",
    }
)
#: Offline tooling that is off unless --groups asks for it, to keep the tool list short.
DEFAULT_EXCLUDED_GROUPS = frozenset({"audio", "config", "plugins", "remix", "set"})

_ANNOTATIONS = {
    "read": {"readOnlyHint": True, "destructiveHint": False, "idempotentHint": True},
    "write": {"readOnlyHint": False, "destructiveHint": False, "idempotentHint": False},
    "destructive": {"readOnlyHint": False, "destructiveHint": True, "idempotentHint": False},
}
_GLOBAL_PROPERTIES = {
    "timeout_ms": {"type": "integer", "minimum": 1, "description": "Request timeout in ms"},
    "dry_run": {"type": "boolean", "description": "Return the planned payload, send nothing"},
}


@dataclass(frozen=True)
class ToolSpec:
    name: str
    command: tuple[str, ...]
    description: str
    side_effect: str
    input_schema: dict[str, Any]
    params: tuple[click.Parameter, ...] = field(repr=False)

    @property
    def annotations(self) -> dict[str, bool]:
        return {**_ANNOTATIONS[self.side_effect], "openWorldHint": False}


def _json_type(param: click.Parameter) -> dict[str, Any]:
    if isinstance(param, click.Option) and param.is_flag:
        return {"type": "boolean"}
    kind = param.type
    if isinstance(kind, click.Choice):
        found: dict[str, Any] = {"type": "string", "enum": [str(c) for c in kind.choices]}
    elif isinstance(kind, click.types.IntParamType):
        found = {"type": "integer"}
    elif isinstance(kind, click.types.FloatParamType):
        found = {"type": "number"}
    elif isinstance(kind, click.types.BoolParamType):
        found = {"type": "boolean"}
    else:
        found = {"type": "string"}
    if param.nargs == -1 or param.multiple:
        return {"type": "array", "items": found}
    return found


def _schema(params: tuple[click.Parameter, ...], destructive: bool) -> dict[str, Any]:
    properties: dict[str, Any] = {}
    required = []
    for param in params:
        prop = _json_type(param)
        help_text = getattr(param, "help", None)
        if help_text:
            prop["description"] = help_text
        properties[param.name] = prop
        if param.required:
            required.append(param.name)
    for key, value in _GLOBAL_PROPERTIES.items():
        properties.setdefault(key, value)
    if destructive:
        properties["confirm"] = {
            "type": "boolean",
            "description": "Required: true to run this destructive command",
        }
    return {"type": "object", "properties": properties, "required": required}


def _leaves(command: click.Command, path: tuple[str, ...]) -> list[tuple[tuple[str, ...], Any]]:
    if isinstance(command, click.Group):
        found = []
        for name, child in command.commands.items():
            found.extend(_leaves(child, (*path, name)))
        return found
    return [(path, command)]


def all_command_groups() -> frozenset[str]:
    """Every top-level CLI command group registered in COMMAND_DESCRIPTORS."""
    return frozenset(d.command_name.split()[0] for d in COMMAND_DESCRIPTORS)


def build_tools(*, groups: frozenset[str] | None = None, read_only: bool = False) -> list[ToolSpec]:
    """Tools for the CLI's commands; groups keeps only commands whose first word is listed."""
    from ..app_factory import create_app

    side_effects = {d.command_name: d.side_effect.kind for d in COMMAND_DESCRIPTORS}
    root = get_command(create_app(plugin_sources=(), env={}))
    tools = []
    for path, command in _leaves(root, ()):
        name = " ".join(path)
        kind = side_effects.get(name)
        if kind is None or name in EXCLUDED_COMMANDS:
            continue
        if groups is None and path[0] in DEFAULT_EXCLUDED_GROUPS:
            continue
        if groups is not None and path[0] not in groups:
            continue
        if read_only and kind != "read":
            continue
        # "confirm" is the only way to confirm a destructive tool, so its own --yes stays hidden.
        hidden = {"help", "yes"} if kind == "destructive" else {"help"}
        params = tuple(p for p in command.params if p.name not in hidden and p.expose_value)
        tools.append(
            ToolSpec(
                name=name.replace(" ", "_").replace("-", "_"),
                command=path,
                description=(command.help or name).split("\n\n")[0].strip(),
                side_effect=kind,
                input_schema=_schema(params, kind == "destructive"),
                params=params,
            )
        )
    return tools


def _text(value: Any) -> str:
    return value if isinstance(value, str) else json.dumps(value)


def invalid_argument(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def require_positive_int(name: str, value: Any) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value < 1:
        raise invalid_argument(
            f"{name} must be an integer >= 1, got {value!r}", f"Pass {name} as a positive integer."
        )
    return value


def _values(param: click.Parameter, value: Any) -> list[Any]:
    if param.nargs != -1 and not param.multiple:
        return [value]
    if not isinstance(value, list):
        raise invalid_argument(
            f"{param.name} must be an array, got {type(value).__name__}",
            f"Pass {param.name} as a JSON array.",
        )
    return value


def command_argv(spec: ToolSpec, arguments: dict[str, Any]) -> list[str]:
    """The command line for one tool call: options, then a "--" separator and positionals."""
    options: list[str] = []
    positionals: list[str] = []
    for param in spec.params:
        if param.name == "dry_run":
            continue
        value = arguments.get(param.name)
        if value is None:
            continue
        if isinstance(param, click.Argument):
            positionals.extend(_text(item) for item in _values(param, value))
            continue
        flag = next(opt for opt in param.opts if opt.startswith("--"))
        if param.is_flag:
            if value:
                options.append(flag)
            elif param.secondary_opts:
                options.append(param.secondary_opts[0])
            continue
        for item in _values(param, value):
            options.extend([flag, _text(item)])
    # The separator keeps negative numbers such as -2 from being read as options.
    return [*spec.command, *options, "--", *positionals]
