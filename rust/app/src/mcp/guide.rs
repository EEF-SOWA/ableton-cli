//! AI discovery, intent routing, and MCP resources for `ableton-cli-mcp`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::tools::{DEFAULT_EXCLUDED_GROUPS, ToolSpec};
use super::{dumps_indented, py_repr};

pub const FIND_TOOL_NAME: &str = "ableton_find_tool";
pub const DESCRIBE_TOOL_NAME: &str = "ableton_describe_tool";
pub const ROUTING_GUIDE_URI: &str = "ableton://guide/routing";
pub const GROUPS_GUIDE_URI: &str = "ableton://guide/groups";

pub const SERVER_INSTRUCTIONS: &str = concat!(
    "You control Ableton Live through ableton-cli-mcp. ",
    "Before mutating a live Set, run wait_ready, doctor, and tracks_list. ",
    "Use ableton_find_tool(query) whenever you are unsure which command to call \u{2014} it searches ",
    "all CLI commands (including offline 'set' commands) and returns Ableton-specific routing ",
    "advice across 4 layers: (1) dedicated commands (tracks, clip, device, browser), ",
    "(2) generic LOM inspection/calls (lom_describe, lom_get, lom_set, lom_query, lom_call), ",
    "(3) macOS Live menu/file automation (live_menu_*, live_set_*), and ",
    "(4) offline .als editing (set_*). ",
    "Destructive tools require confirm=true; dry_run=true previews without changing Live.",
);

pub struct IntentRoute {
    pub topic: &'static str,
    pub keywords: &'static [&'static str],
    pub tools: &'static [&'static str],
    pub guidance: &'static str,
}

pub const INTENT_ROUTES: &[IntentRoute] = &[
    IntentRoute {
        topic: "freeze_unfreeze_flatten",
        keywords: &["freeze", "unfreeze", "flatten", "프리즈", "플래튼"],
        tools: &[
            "live_menu_freeze",
            "live_menu_unfreeze",
            "live_menu_flatten",
            "live_menu_bounce",
        ],
        guidance: concat!(
            "Live API has no freeze/flatten method. Use live_menu_freeze(track), ",
            "live_menu_unfreeze(track), and live_menu_flatten(track, confirm=True). ",
            "Live 12.4.6 has no Edit > Flatten, so live_menu_flatten bounces the frozen track ",
            "(Bounce Track in Place) and returns via='Bounce Track in Place'.",
        ),
    },
    IntentRoute {
        topic: "bounce_in_place",
        keywords: &["bounce", "render in place", "바운스"],
        tools: &["live_menu_bounce"],
        guidance: "Use live_menu_bounce(track=N, confirm=True) for Edit > Bounce Track in Place.",
    },
    IntentRoute {
        topic: "group_tracks",
        keywords: &["group", "ungroup", "bus", "그룹"],
        tools: &["live_menu_group", "live_menu_ungroup", "set_group_create"],
        guidance: concat!(
            "In a running Set (macOS), use live_menu_group(first, last) or ",
            "live_menu_ungroup(track). Offline on a saved .als file, use set_group_create.",
        ),
    },
    IntentRoute {
        topic: "automation_envelope",
        keywords: &[
            "automation",
            "envelope",
            "curve",
            "sweep",
            "오토메이션",
            "엔벨로프",
        ],
        tools: &[
            "clip_envelope_set",
            "clip_envelope_shape",
            "set_automation_write",
            "lom_query",
        ],
        guidance: concat!(
            "Session clip envelopes: clip_envelope_set / clip_envelope_shape (or lom_query/call on ",
            "kind='envelope'). Arrangement automation: Live 12 refuses arrangement clip envelopes ",
            "over the API \u{2014} save with live_set_save, edit offline with set_automation_write / ",
            "set_automation_shape (needs --groups set or --all-groups), then live_set_open.",
        ),
    },
    IntentRoute {
        topic: "save_open_restart",
        keywords: &[
            "save",
            "open",
            "restart",
            "reload",
            "als",
            "저장",
            "열기",
            "재시작",
        ],
        tools: &[
            "live_set_save",
            "live_set_open",
            "live_set_restart",
            "live_dialog_status",
        ],
        guidance: concat!(
            "Live API cannot save or open Sets. On macOS without --headless, song_save saves ",
            "to a new .als through File > Save Live Set As. Use live_set_save to save in ",
            "place, and live_set_open and live_set_restart.",
        ),
    },
    IntentRoute {
        topic: "export_audio_capture",
        keywords: &[
            "export",
            "render",
            "mixdown",
            "bounce mix",
            "stem",
            "익스포트",
            "렌더",
        ],
        tools: &[
            "session_capture_mix",
            "session_capture_tracks",
            "session_capture_direct",
            "live_menu_run",
        ],
        guidance: concat!(
            "Live API has no export_audio method. For automated audio capture inside Live, use ",
            "session_capture_mix, session_capture_tracks, or session_capture_direct. ",
            "For Live's Export dialog, call live_menu_run(menu='File', ",
            "item='Export Audio/Video...').",
        ),
    },
    IntentRoute {
        topic: "back_to_arrangement",
        keywords: &["back to arrangement", "back_to_arranger", "arranger"],
        tools: &["lom_set", "live_menu_run"],
        guidance: concat!(
            "Use lom_set(kind='song', prop='back_to_arranger', value='false') or per track with ",
            "kind='track', track=N. Fallback: live_menu_run(menu='Playback', ",
            "item='Back to Arrangement').",
        ),
    },
    IntentRoute {
        topic: "plugins_devices_parameters",
        keywords: &[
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
        ],
        tools: &[
            "browser_search",
            "browser_load",
            "device_insert",
            "device_parameters_list",
            "device_parameter_set_display",
            "device_parameter_select",
            "plugin_window_open",
        ],
        guidance: concat!(
            "Native devices: device_insert. VST3/AU/M4L: browser_search then browser_load. ",
            "Inspect parameters with device_parameters_list first: use device_parameter_select ",
            "for quantized/stepped items and device_parameter_set_display for continuous units ",
            "(dB/Hz/ms). Open a plug-in GUI with plugin_window_open.",
        ),
    },
    IntentRoute {
        topic: "sidechain",
        keywords: &["sidechain", "duck", "compressor", "사이드체인"],
        tools: &["device_sidechain_get", "device_sidechain_set"],
        guidance: "Sidechain routing is supported on Ableton Compressor via device_sidechain_get/set.",
    },
    IntentRoute {
        topic: "midi_notes_composition",
        keywords: &[
            "midi", "note", "chord", "melody", "drum", "pattern", "arp", "quantize", "미디",
            "노트", "코드",
        ],
        tools: &[
            "clip_notes_add",
            "clip_notes_get",
            "clip_notes_replace",
            "clip_chords_set",
            "clip_melody_set",
            "live_menu_to_midi",
        ],
        guidance: concat!(
            "Session MIDI clips: clip_notes_add/get/replace/quantize/humanize, clip_chords_set, ",
            "clip_melody_set. Arrangement MIDI clips: arrangement_clip_notes_*. ",
            "Audio-to-MIDI conversion: live_menu_to_midi(kind='melody|harmony|drums|slice', ...).",
        ),
    },
    IntentRoute {
        topic: "warp_gain_transpose",
        keywords: &[
            "warp",
            "marker",
            "gain",
            "transpose",
            "pitch",
            "audio clip",
            "워프",
            "게인",
        ],
        tools: &[
            "clip_warp_set",
            "clip_warp_marker_add",
            "clip_gain_set",
            "clip_transpose_set",
            "arrangement_clip_gain_set",
        ],
        guidance: concat!(
            "Audio clip properties use clip_warp_*, clip_gain_set, clip_transpose_set ",
            "(or arrangement_clip_* for arrangement clips). Set loop before markers when slicing.",
        ),
    },
    IntentRoute {
        topic: "replace_clip_audio",
        keywords: &[
            "replace audio",
            "replace file",
            "swap wav",
            "오디오 교체",
            "파일 교체",
        ],
        tools: &["set_clip_replace_audio", "live_set_save", "live_set_open"],
        guidance: concat!(
            "Live 12.4 has no Clip.replace_file API. clip_file_replace and ",
            "arrangement_clip_file_replace delete the clip, create one from the new file, and ",
            "restore its properties. The result's lost field lists what is dropped, such as ",
            "warp_markers and envelopes. To keep them, save with live_set_save, swap the ",
            "clip's audio file offline with set_clip_replace_audio (preserves warp markers, ",
            "gain, and envelopes; needs --groups set or --all-groups), then live_set_open.",
        ),
    },
    IntentRoute {
        topic: "follow_actions",
        keywords: &[
            "follow action",
            "follow_action",
            "launch box",
            "팔로우 액션",
        ],
        tools: &["set_follow_action", "live_set_save", "live_set_open"],
        guidance: concat!(
            "Live API does not expose clip follow actions. Save the Set with live_set_save, ",
            "edit offline with set_follow_action (needs --groups set or --all-groups), ",
            "then reopen with live_set_open.",
        ),
    },
    IntentRoute {
        topic: "lom_introspection",
        keywords: &[
            "lom",
            "api",
            "property",
            "method",
            "take lane",
            "tuning",
            "groove",
            "cue",
            "menu",
        ],
        tools: &[
            "lom_describe",
            "lom_get",
            "lom_set",
            "lom_query",
            "lom_call",
            "live_menu_list",
        ],
        guidance: concat!(
            "Use lom_describe(kind=...) to inspect every whitelisted property/method on any Live ",
            "object (song, track, return_track, master_track, clip, arrangement_clip, clip_slot, ",
            "device, parameter, envelope, take_lane, groove, cue_point, tuning_system, browser). ",
            "Use live_menu_list() to discover any Live menu bar command.",
        ),
    },
];

pub fn meta_tool_specs() -> Vec<Value> {
    vec![
        json!({
            "name": FIND_TOOL_NAME,
            "description": concat!(
                "Search all ableton-cli tools and Ableton workflow routes by keyword or intent ",
                "(e.g. 'freeze', 'automation', 'export', 'sidechain', 'vst', 'tempo'). ",
                "Use this first when you are not sure which tool to call.",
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
                        "description": "Include tools from groups not currently exposed in this MCP session (default true)",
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
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            },
        }),
        json!({
            "name": DESCRIBE_TOOL_NAME,
            "description": concat!(
                "Return the full input schema, side-effect level, CLI equivalent, and exposure status ",
                "for one ableton-cli tool (by MCP tool name or CLI command name).",
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tool": {
                        "type": "string",
                        "description": "MCP tool name (e.g. clip_notes_add) or CLI command ('clip notes add')",
                    },
                },
                "required": ["tool"],
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            },
        }),
    ]
}

fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace(['_', '-'], " ")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn score_tool(spec: &ToolSpec, terms: &[String], raw_query: &str) -> i32 {
    if terms.is_empty() {
        return 0;
    }
    let hay_name = spec.name.to_lowercase();
    let hay_cmd = spec.command.join(" ").to_lowercase();
    let hay_desc = spec.description.to_lowercase();
    let mut param_parts = Vec::new();
    if let Some(props) = spec
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
    {
        for (k, v) in props {
            if let Some(obj) = v.as_object() {
                let desc = obj.get("description").and_then(Value::as_str).unwrap_or("");
                param_parts.push(format!("{k} {desc}"));
            }
        }
    }
    let hay_params = param_parts.join(" ").to_lowercase();
    let cmd_words: Vec<&str> = hay_cmd.split_whitespace().collect();

    let mut score = 0;
    if hay_name.contains(raw_query) || hay_cmd.contains(raw_query) {
        score += 12;
    }
    for term in terms {
        if cmd_words.contains(&term.as_str()) {
            score += 6;
        } else if hay_name.contains(term.as_str()) {
            score += 4;
        }
        if hay_desc.contains(term.as_str()) {
            score += 3;
        }
        if hay_params.contains(term.as_str()) {
            score += 1;
        }
    }
    score
}

fn matching_routes(raw_query: &str, terms: &[String]) -> Vec<Value> {
    let mut hits = Vec::new();
    for route in INTENT_ROUTES {
        let matched = route.keywords.iter().any(|kw| {
            raw_query.contains(kw)
                || terms
                    .iter()
                    .any(|t| kw.contains(t.as_str()) || t.contains(kw))
        });
        if matched {
            hits.push(json!({
                "topic": route.topic,
                "recommended_tools": route.tools,
                "guidance": route.guidance,
            }));
        }
    }
    hits
}

fn group_summary(all_tools: &[ToolSpec], exposed_names: &BTreeSet<String>) -> Map<String, Value> {
    let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for spec in all_tools {
        let grp = spec.command[0].as_str();
        let entry = counts.entry(grp).or_insert((0, 0));
        entry.0 += 1;
        if exposed_names.contains(&spec.name) {
            entry.1 += 1;
        }
    }
    let mut out = Map::new();
    for (grp, (total, exposed)) in counts {
        out.insert(
            grp.to_string(),
            json!({
                "total": total,
                "exposed": exposed,
                "default_hidden": DEFAULT_EXCLUDED_GROUPS.contains(&grp),
            }),
        );
    }
    out
}

pub fn search_tools(
    query: &str,
    all_tools: &[ToolSpec],
    exposed_names: &BTreeSet<String>,
    group: Option<&str>,
    include_hidden: bool,
    limit: i64,
) -> Value {
    let raw_query = query.trim().to_lowercase();
    let terms = tokens(&raw_query);
    let routes = matching_routes(&raw_query, &terms);
    let mut recommended = BTreeSet::new();
    for route in &routes {
        if let Some(tools) = route.get("recommended_tools").and_then(Value::as_array) {
            for tool in tools {
                if let Some(s) = tool.as_str() {
                    recommended.insert(s);
                }
            }
        }
    }

    let mut scored: Vec<(i32, &ToolSpec)> = Vec::new();
    for spec in all_tools {
        if let Some(g) = group
            && !g.is_empty()
            && spec.command[0] != g
        {
            continue;
        }
        if !include_hidden && !exposed_names.contains(&spec.name) {
            continue;
        }
        let mut score = score_tool(spec, &terms, &raw_query);
        if recommended.contains(spec.name.as_str()) {
            score += 8;
        }
        if score > 0 {
            scored.push((score, spec));
        }
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                (!exposed_names.contains(&a.1.name)).cmp(&(!exposed_names.contains(&b.1.name)))
            })
            .then_with(|| a.1.name.cmp(&b.1.name))
    });

    let cap = limit.clamp(1, 50) as usize;
    let mut matches = Vec::new();
    let mut hidden_hits = BTreeSet::new();
    for (_score, spec) in scored.into_iter().take(cap) {
        let exposed = exposed_names.contains(&spec.name);
        if !exposed {
            hidden_hits.insert(spec.command[0].as_str());
        }
        matches.push(json!({
            "tool": spec.name,
            "command": spec.command.join(" "),
            "group": spec.command[0],
            "side_effect": spec.side_effect.as_str(),
            "exposed": exposed,
            "description": spec.description,
            "required_args": spec.required_args(),
        }));
    }

    let hint = if hidden_hits.is_empty() {
        Value::Null
    } else {
        let groups_csv: Vec<&str> = hidden_hits.into_iter().collect();
        Value::String(format!(
            "Some matching tools belong to groups not exposed in this session ({}). Restart ableton-cli-mcp with --all-groups or --groups ... to call them directly.",
            groups_csv.join(",")
        ))
    };

    json!({
        "query": query,
        "match_count": matches.len(),
        "matches": matches,
        "routes": routes,
        "hint": hint,
        "groups": Value::Object(group_summary(all_tools, exposed_names)),
    })
}

pub fn describe_tool(
    tool_name: &str,
    all_tools: &[ToolSpec],
    exposed_names: &BTreeSet<String>,
) -> (bool, Value) {
    let normalized = tool_name.trim().to_lowercase().replace([' ', '-'], "_");
    let Some(spec) = all_tools.iter().find(|s| s.name == normalized) else {
        return (
            false,
            json!({
                "ok": false,
                "error": {
                    "code": "UNKNOWN_TOOL",
                    "message": format!("No ableton-cli tool named {}", py_repr(tool_name)),
                    "hint": format!("Call {FIND_TOOL_NAME} to search available tools."),
                },
            }),
        );
    };
    let command = spec.command.join(" ");
    (
        true,
        json!({
            "ok": true,
            "result": {
                "tool": spec.name,
                "command": command,
                "cli_example": format!("ableton-cli --output json {command}"),
                "group": spec.command[0],
                "side_effect": spec.side_effect.as_str(),
                "exposed": exposed_names.contains(&spec.name),
                "description": spec.description,
                "annotations": spec.annotations(),
                "input_schema": spec.input_schema,
            },
        }),
    )
}

pub fn routing_guide_markdown() -> String {
    let mut lines = vec![
        "# Ableton Live CLI & MCP Routing Guide".to_string(),
        String::new(),
        "Pick the most direct layer for each operation:".to_string(),
        concat!(
            "1. **Dedicated commands** (`tracks_*`, `track_*`, `clip_*`, `arrangement_*`, `device_*`, ",
            "`browser_*`, `transport_*`, `scenes_*`) for structured reads/writes.",
        )
        .to_string(),
        concat!(
            "2. **Generic LOM** (`lom_describe`, `lom_get`, `lom_set`, `lom_query`, `lom_call`) ",
            "for any Live Object Model property/method not wrapped by a dedicated command.",
        )
        .to_string(),
        concat!(
            "3. **macOS Live Menu & Set** (`live_menu_*`, `live_set_*`, `live_dialog_*`) for Live ",
            "features missing from the Remote Script API (Group, Freeze/Unfreeze, Flatten, Bounce, ",
            "Save/Open/Restart, arbitrary menu items).",
        )
        .to_string(),
        concat!(
            "4. **Offline `.als` editing** (`set_*`, enable via `--all-groups` or `--groups set`) ",
            "for arrangement automation, tempo curves, and locators on saved Live 12 Sets.",
        )
        .to_string(),
        String::new(),
        "## Safety & Preflight".to_string(),
        "- Run `wait_ready`, `doctor`, and `tracks_list` before mutating a Set.".to_string(),
        "- Destructive tools require `confirm: true`; pass `dry_run: true` to preview.".to_string(),
        "- Call `ableton_find_tool` whenever unsure which command handles a task.".to_string(),
        String::new(),
        "## Common Intent Routes".to_string(),
    ];
    for route in INTENT_ROUTES {
        let tools_str: Vec<String> = route.tools.iter().map(|t| format!("`{t}`")).collect();
        lines.push(format!(
            "- **{}** ({}): {}",
            route.topic,
            tools_str.join(", "),
            route.guidance
        ));
    }
    lines.join("\n") + "\n"
}

pub fn groups_guide_json(all_tools: &[ToolSpec], exposed_names: &BTreeSet<String>) -> String {
    let payload = json!({
        "total_tools": all_tools.len(),
        "exposed_tools": exposed_names.len(),
        "groups": Value::Object(group_summary(all_tools, exposed_names)),
    });
    dumps_indented(&payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tools::{all_command_groups, build_tools};

    #[test]
    fn search_and_describe_cover_hidden_tools_and_routes() {
        let all = build_tools(Some(&all_command_groups()), false);
        let exposed = BTreeSet::from(["tracks_list".to_string(), "live_menu_freeze".to_string()]);
        let found = search_tools("arrangement automation", &all, &exposed, None, true, 12);
        let matches = found["matches"].as_array().unwrap();
        assert!(
            matches
                .iter()
                .any(|m| m["tool"] == "set_automation_write" && m["exposed"] == false)
        );
        let routes = found["routes"].as_array().unwrap();
        assert!(routes.iter().any(|r| r["topic"] == "automation_envelope"));
        assert!(found["hint"].as_str().unwrap().contains("set"));

        let (ok, desc) = describe_tool("set automation write", &all, &exposed);
        assert!(ok);
        assert_eq!(desc["result"]["tool"], "set_automation_write");
        assert_eq!(desc["result"]["exposed"], false);

        let (ok_missing, err) = describe_tool("nonexistent_tool", &all, &exposed);
        assert!(!ok_missing);
        assert_eq!(err["error"]["code"], "UNKNOWN_TOOL");
    }

    #[test]
    fn guides_render_markdown_and_group_counts() {
        let all = build_tools(Some(&all_command_groups()), false);
        let exposed = BTreeSet::from(["tracks_list".to_string(), "live_menu_freeze".to_string()]);
        let md = routing_guide_markdown();
        assert!(md.contains("Ableton Live CLI & MCP Routing Guide"));
        let groups: Value = serde_json::from_str(&groups_guide_json(&all, &exposed)).unwrap();
        assert_eq!(groups["total_tools"], all.len());
        assert_eq!(groups["exposed_tools"], 2);
        assert_eq!(groups["groups"]["set"]["exposed"], 0);
    }
}
