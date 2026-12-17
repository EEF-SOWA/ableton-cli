"""AI discovery, intent routing, and MCP resources for ableton-cli-mcp.

Provides two lightweight read-only meta-tools (``ableton_find_tool`` and
``ableton_describe_tool``) plus MCP resources and server instructions so an AI
client can navigate Ableton Live's ~300 commands, LOM properties/methods, macOS
menu routes, and offline ``.als`` editing without guessing.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Any

from .tools import DEFAULT_EXCLUDED_GROUPS, ToolSpec

FIND_TOOL_NAME = "ableton_find_tool"
DESCRIBE_TOOL_NAME = "ableton_describe_tool"
ROUTING_GUIDE_URI = "ableton://guide/routing"
GROUPS_GUIDE_URI = "ableton://guide/groups"

SERVER_INSTRUCTIONS = (
    "You control Ableton Live through ableton-cli-mcp. "
    "Before mutating a live Set, run wait_ready, doctor, and tracks_list. "
    "Use ableton_find_tool(query) whenever you are unsure which command to call — it searches "
    "all CLI commands (including offline 'set' commands) and returns Ableton-specific routing "
    "advice across 4 layers: (1) dedicated commands (tracks, clip, device, browser), "
    "(2) generic LOM inspection/calls (lom_describe, lom_get, lom_set, lom_query, lom_call), "
    "(3) macOS Live menu/file automation (live_menu_*, live_set_*), and "
    "(4) offline .als editing (set_*). "
    "Destructive tools require confirm=true; dry_run=true previews without changing Live."
)


@dataclass(frozen=True)
class IntentRoute:
    topic: str
    keywords: tuple[str, ...]
    tools: tuple[str, ...]
    guidance: str


INTENT_ROUTES: tuple[IntentRoute, ...] = (
    IntentRoute(
        topic="freeze_unfreeze_flatten",
        keywords=("freeze", "unfreeze", "flatten", "프리즈", "플래튼"),
        tools=("live_menu_freeze", "live_menu_unfreeze", "live_menu_flatten", "live_menu_bounce"),
        guidance=(
            "Live API has no freeze/flatten method. Use live_menu_freeze(track), "
            "live_menu_unfreeze(track), and live_menu_flatten(track, confirm=True). "
            "Live 12.4.6 has no Edit > Flatten, so live_menu_flatten bounces the frozen track "
            "(Bounce Track in Place) and returns via='Bounce Track in Place'."
        ),
    ),
    IntentRoute(
        topic="bounce_in_place",
        keywords=("bounce", "render in place", "바운스"),
        tools=("live_menu_bounce",),
        guidance="Use live_menu_bounce(track=N, confirm=True) for Edit > Bounce Track in Place.",
    ),
    IntentRoute(
        topic="group_tracks",
        keywords=("group", "ungroup", "bus", "그룹"),
        tools=("live_menu_group", "live_menu_ungroup", "set_group_create"),
        guidance=(
            "In a running Set (macOS), use live_menu_group(first, last) or "
            "live_menu_ungroup(track). Offline on a saved .als file, use set_group_create."
        ),
    ),
    IntentRoute(
        topic="automation_envelope",
        keywords=("automation", "envelope", "curve", "sweep", "오토메이션", "엔벨로프"),
        tools=("clip_envelope_set", "clip_envelope_shape", "set_automation_write", "lom_query"),
        guidance=(
            "Session clip envelopes: clip_envelope_set / clip_envelope_shape (or lom_query/call on "
            "kind='envelope'). Arrangement automation: Live 12 refuses arrangement clip envelopes "
            "over the API — save with live_set_save, edit offline with set_automation_write / "
            "set_automation_shape (needs --groups set or --all-groups), then live_set_open."
        ),
    ),
    IntentRoute(
        topic="save_open_restart",
        keywords=("save", "open", "restart", "reload", "als", "저장", "열기", "재시작"),
        tools=("live_set_save", "live_set_open", "live_set_restart", "live_dialog_status"),
        guidance=(
            "Live API cannot save or open Sets. On macOS without --headless, song_save saves "
            "to a new .als through File > Save Live Set As. Use live_set_save to save in "
            "place, and live_set_open and live_set_restart."
        ),
    ),
    IntentRoute(
        topic="export_audio_capture",
        keywords=("export", "render", "mixdown", "bounce mix", "stem", "익스포트", "렌더"),
        tools=(
            "session_capture_mix",
            "session_capture_tracks",
            "session_capture_direct",
            "live_menu_run",
        ),
        guidance=(
            "Live API has no export_audio method. For automated audio capture inside Live, use "
            "session_capture_mix, session_capture_tracks, or session_capture_direct. "
            "For Live's Export dialog, call live_menu_run(menu='File', "
            "item='Export Audio/Video...')."
        ),
    ),
    IntentRoute(
        topic="back_to_arrangement",
        keywords=("back to arrangement", "back_to_arranger", "arranger"),
        tools=("lom_set", "live_menu_run"),
        guidance=(
            "Use lom_set(kind='song', prop='back_to_arranger', value='false') or per track with "
            "kind='track', track=N. Fallback: live_menu_run(menu='Playback', "
            "item='Back to Arrangement')."
        ),
    ),
    IntentRoute(
        topic="plugins_devices_parameters",
        keywords=(
            "plugin",
            "vst",
            "vst3",
            "au",
            "device",
            "parameter",
            "synth",
            "effect",
            "플러그인",
            "파라미터",
        ),
        tools=(
            "browser_search",
            "browser_load",
            "device_insert",
            "device_parameters_list",
            "device_parameter_set_display",
            "device_parameter_select",
            "plugin_window_open",
        ),
        guidance=(
            "Native devices: device_insert. VST3/AU/M4L: browser_search then browser_load. "
            "Inspect parameters with device_parameters_list first: use device_parameter_select "
            "for quantized/stepped items and device_parameter_set_display for continuous units "
            "(dB/Hz/ms). Open a plug-in GUI with plugin_window_open."
        ),
    ),
    IntentRoute(
        topic="sidechain",
        keywords=("sidechain", "duck", "compressor", "사이드체인"),
        tools=("device_sidechain_get", "device_sidechain_set"),
        guidance=(
            "Sidechain routing is supported on Ableton Compressor via device_sidechain_get/set."
        ),
    ),
    IntentRoute(
        topic="midi_notes_composition",
        keywords=(
            "midi",
            "note",
            "chord",
            "melody",
            "drum",
            "pattern",
            "arp",
            "quantize",
            "미디",
            "노트",
            "코드",
        ),
        tools=(
            "clip_notes_add",
            "clip_notes_get",
            "clip_notes_replace",
            "clip_chords_set",
            "clip_melody_set",
            "live_menu_to_midi",
        ),
        guidance=(
            "Session MIDI clips: clip_notes_add/get/replace/quantize/humanize, clip_chords_set, "
            "clip_melody_set. Arrangement MIDI clips: arrangement_clip_notes_*. "
            "Audio-to-MIDI conversion: live_menu_to_midi(kind='melody|harmony|drums|slice', ...)."
        ),
    ),
    IntentRoute(
        topic="warp_gain_transpose",
        keywords=("warp", "marker", "gain", "transpose", "pitch", "audio clip", "워프", "게인"),
        tools=(
            "clip_warp_set",
            "clip_warp_marker_add",
            "clip_gain_set",
            "clip_transpose_set",
            "arrangement_clip_gain_set",
        ),
        guidance=(
            "Audio clip properties use clip_warp_*, clip_gain_set, clip_transpose_set "
            "(or arrangement_clip_* for arrangement clips). Set loop before markers when slicing."
        ),
    ),
    IntentRoute(
        topic="replace_clip_audio",
        keywords=("replace audio", "replace file", "swap wav", "오디오 교체", "파일 교체"),
        tools=("set_clip_replace_audio", "live_set_save", "live_set_open"),
        guidance=(
            "Live 12.4 has no Clip.replace_file API. clip_file_replace and "
            "arrangement_clip_file_replace delete the clip, create one from the new file, and "
            "restore its properties. The result's lost field lists what is dropped, such as "
            "warp_markers and envelopes. To keep them, save with live_set_save, swap the "
            "clip's audio file offline with set_clip_replace_audio (preserves warp markers, "
            "gain, and envelopes; needs --groups set or --all-groups), then live_set_open."
        ),
    ),
    IntentRoute(
        topic="follow_actions",
        keywords=("follow action", "follow_action", "launch box", "팔로우 액션"),
        tools=("set_follow_action", "live_set_save", "live_set_open"),
        guidance=(
            "Live API does not expose clip follow actions. Save the Set with live_set_save, "
            "edit offline with set_follow_action (needs --groups set or --all-groups), "
            "then reopen with live_set_open."
        ),
    ),
    IntentRoute(
        topic="lom_introspection",
        keywords=(
            "lom",
            "api",
            "property",
            "method",
            "take lane",
            "tuning",
            "groove",
            "cue",
            "menu",
        ),
        tools=("lom_describe", "lom_get", "lom_set", "lom_query", "lom_call", "live_menu_list"),
        guidance=(
            "Use lom_describe(kind=...) to inspect every whitelisted property/method on any Live "
            "object (song, track, return_track, master_track, clip, arrangement_clip, clip_slot, "
            "device, parameter, envelope, take_lane, groove, cue_point, tuning_system, browser). "
            "Use live_menu_list() to discover any Live menu bar command."
        ),
    ),
)

META_TOOL_SPECS: tuple[dict[str, Any], ...] = (
    {
        "name": FIND_TOOL_NAME,
        "description": (
            "Search all ableton-cli tools and Ableton workflow routes by keyword or intent "
            "(e.g. 'freeze', 'automation', 'export', 'sidechain', 'vst', 'tempo'). "
            "Use this first when you are not sure which tool to call."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "What you want to do in Ableton Live (keyword or phrase)",
                },
                "group": {
                    "type": "string",
                    "description": "Optional command group filter (e.g. clip, lom, set, live-menu)",
                },
                "include_hidden": {
                    "type": "boolean",
                    "description": (
                        "Include tools from groups not currently exposed in this MCP session "
                        "(default true)"
                    ),
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 50,
                    "description": "Maximum number of matching tools to return (default 12)",
                },
            },
            "required": ["query"],
        },
        "annotations": {
            "readOnlyHint": True,
            "destructiveHint": False,
            "idempotentHint": True,
            "openWorldHint": False,
        },
    },
    {
        "name": DESCRIBE_TOOL_NAME,
        "description": (
            "Return the full input schema, side-effect level, CLI equivalent, and exposure status "
            "for one ableton-cli tool (by MCP tool name or CLI command name)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "tool": {
                    "type": "string",
                    "description": (
                        "MCP tool name (e.g. clip_notes_add) or CLI command ('clip notes add')"
                    ),
                },
            },
            "required": ["tool"],
        },
        "annotations": {
            "readOnlyHint": True,
            "destructiveHint": False,
            "idempotentHint": True,
            "openWorldHint": False,
        },
    },
)


def _tokens(text: str) -> list[str]:
    cleaned = text.lower().replace("_", " ").replace("-", " ")
    return [tok for tok in cleaned.split() if tok]


def _score_tool(spec: ToolSpec, terms: list[str], raw_query: str) -> int:
    if not terms:
        return 0
    hay_name = spec.name.lower()
    hay_cmd = " ".join(spec.command).lower()
    hay_desc = spec.description.lower()
    props = spec.input_schema.get("properties") or {}
    hay_params = " ".join(
        f"{k} {v.get('description', '')}" for k, v in props.items() if isinstance(v, dict)
    ).lower()

    score = 0
    if raw_query in hay_name or raw_query in hay_cmd:
        score += 12
    for term in terms:
        if term in hay_cmd.split():
            score += 6
        elif term in hay_name:
            score += 4
        if term in hay_desc:
            score += 3
        if term in hay_params:
            score += 1
    return score


def _matching_routes(raw_query: str, terms: list[str]) -> list[dict[str, Any]]:
    hits: list[dict[str, Any]] = []
    for route in INTENT_ROUTES:
        matched = any(
            kw in raw_query or any(t in kw or kw in t for t in terms) for kw in route.keywords
        )
        if matched:
            hits.append(
                {
                    "topic": route.topic,
                    "recommended_tools": list(route.tools),
                    "guidance": route.guidance,
                }
            )
    return hits


def _group_summary(all_tools: list[ToolSpec], exposed_names: set[str]) -> dict[str, dict[str, Any]]:
    summary: dict[str, dict[str, Any]] = {}
    for spec in all_tools:
        grp = spec.command[0]
        entry = summary.setdefault(
            grp,
            {
                "total": 0,
                "exposed": 0,
                "default_hidden": grp in DEFAULT_EXCLUDED_GROUPS,
            },
        )
        entry["total"] += 1
        if spec.name in exposed_names:
            entry["exposed"] += 1
    return dict(sorted(summary.items()))


def search_tools(
    query: str,
    *,
    all_tools: list[ToolSpec],
    exposed_names: set[str],
    group: str | None = None,
    include_hidden: bool = True,
    limit: int = 12,
) -> dict[str, Any]:
    """Search CLI tools and intent routes for an AI agent."""
    raw_query = query.strip().lower()
    terms = _tokens(raw_query)
    routes = _matching_routes(raw_query, terms)
    recommended = {tool for route in routes for tool in route["recommended_tools"]}

    scored: list[tuple[int, ToolSpec]] = []
    for spec in all_tools:
        if group and spec.command[0] != group:
            continue
        if not include_hidden and spec.name not in exposed_names:
            continue
        score = _score_tool(spec, terms, raw_query)
        if spec.name in recommended:
            score += 8
        if score > 0:
            scored.append((score, spec))

    scored.sort(key=lambda item: (-item[0], item[1].name not in exposed_names, item[1].name))
    cap = max(1, min(int(limit), 50))
    matches = [
        {
            "tool": spec.name,
            "command": " ".join(spec.command),
            "group": spec.command[0],
            "side_effect": spec.side_effect,
            "exposed": spec.name in exposed_names,
            "description": spec.description,
            "required_args": list(spec.input_schema.get("required") or ()),
        }
        for _score, spec in scored[:cap]
    ]
    hidden_hits = [m["group"] for m in matches if not m["exposed"]]
    hint = None
    if hidden_hits:
        groups_csv = ",".join(sorted(set(hidden_hits)))
        hint = (
            f"Some matching tools belong to groups not exposed in this session ({groups_csv}). "
            f"Restart ableton-cli-mcp with --all-groups or --groups ... to call them directly."
        )
    return {
        "query": query,
        "match_count": len(matches),
        "matches": matches,
        "routes": routes,
        "hint": hint,
        "groups": _group_summary(all_tools, exposed_names),
    }


def describe_tool(
    tool_name: str,
    *,
    all_tools: list[ToolSpec],
    exposed_names: set[str],
) -> tuple[bool, dict[str, Any]]:
    """Return full schema and CLI equivalent for one tool."""
    normalized = tool_name.strip().lower().replace(" ", "_").replace("-", "_")
    match = next((s for s in all_tools if s.name == normalized), None)
    if match is None:
        return False, {
            "ok": False,
            "error": {
                "code": "UNKNOWN_TOOL",
                "message": f"No ableton-cli tool named {tool_name!r}",
                "hint": f"Call {FIND_TOOL_NAME} to search available tools.",
            },
        }
    return True, {
        "ok": True,
        "result": {
            "tool": match.name,
            "command": " ".join(match.command),
            "cli_example": f"ableton-cli --output json {' '.join(match.command)}",
            "group": match.command[0],
            "side_effect": match.side_effect,
            "exposed": match.name in exposed_names,
            "description": match.description,
            "annotations": match.annotations,
            "input_schema": match.input_schema,
        },
    }


def routing_guide_markdown() -> str:
    """Human- and AI-readable Ableton Live control routing guide."""
    lines = [
        "# Ableton Live CLI & MCP Routing Guide",
        "",
        "Pick the most direct layer for each operation:",
        "1. **Dedicated commands** (`tracks_*`, `track_*`, `clip_*`, `arrangement_*`, `device_*`, "
        "`browser_*`, `transport_*`, `scenes_*`) for structured reads/writes.",
        "2. **Generic LOM** (`lom_describe`, `lom_get`, `lom_set`, `lom_query`, `lom_call`) "
        "for any Live Object Model property/method not wrapped by a dedicated command.",
        "3. **macOS Live Menu & Set** (`live_menu_*`, `live_set_*`, `live_dialog_*`) for Live "
        "features missing from the Remote Script API (Group, Freeze/Unfreeze, Flatten, Bounce, "
        "Save/Open/Restart, arbitrary menu items).",
        "4. **Offline `.als` editing** (`set_*`, enable via `--all-groups` or `--groups set`) "
        "for arrangement automation, tempo curves, and locators on saved Live 12 Sets.",
        "",
        "## Safety & Preflight",
        "- Run `wait_ready`, `doctor`, and `tracks_list` before mutating a Set.",
        "- Destructive tools require `confirm: true`; pass `dry_run: true` to preview.",
        "- Call `ableton_find_tool` whenever unsure which command handles a task.",
        "",
        "## Common Intent Routes",
    ]
    for route in INTENT_ROUTES:
        tools_str = ", ".join(f"`{t}`" for t in route.tools)
        lines.append(f"- **{route.topic}** ({tools_str}): {route.guidance}")
    return "\n".join(lines) + "\n"


def groups_guide_json(all_tools: list[ToolSpec], exposed_names: set[str]) -> str:
    """JSON summary of all command groups and their current exposure state."""
    payload = {
        "total_tools": len(all_tools),
        "exposed_tools": len(exposed_names),
        "groups": _group_summary(all_tools, exposed_names),
    }
    return json.dumps(payload, indent=2)
