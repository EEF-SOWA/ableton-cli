//! MCP tool definitions generated from the CLI surface and command registry.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::command_registry::{COMMAND_DESCRIPTORS, SideEffectKind};

use super::{dumps, py_truthy, py_value_repr};

const COMMAND_SURFACE_SNAPSHOT: &str = include_str!("../../assets/command_surface_snapshot.json");

/// Shell setup, plugin management and streaming commands make no sense as tool calls.
pub const EXCLUDED_COMMANDS: &[&str] = &[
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
];

/// Offline tooling that is off unless `--groups` asks for it, to keep the tool list short.
pub const DEFAULT_EXCLUDED_GROUPS: &[&str] = &["audio", "config", "plugins", "remix", "set"];

#[derive(Clone, Debug)]
pub struct ParamSpec {
    pub name: String,
    pub kind: String,
    pub is_flag: bool,
    pub opts: Vec<String>,
    pub secondary_opts: Vec<String>,
    pub nargs: i64,
    pub multiple: bool,
}

#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: String,
    pub command: Vec<String>,
    pub description: String,
    pub side_effect: SideEffectKind,
    pub input_schema: Value,
    pub params: Vec<ParamSpec>,
}

impl ToolSpec {
    pub fn annotations(&self) -> Value {
        match self.side_effect {
            SideEffectKind::Read => json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            }),
            SideEffectKind::Write => json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false,
            }),
            SideEffectKind::Destructive => json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false,
                "openWorldHint": false,
            }),
        }
    }

    pub fn required_args(&self) -> Vec<String> {
        self.input_schema
            .get("required")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub fn all_command_groups() -> BTreeSet<String> {
    COMMAND_DESCRIPTORS
        .iter()
        .filter_map(|d| d.command_name.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

fn json_type(param: &Value) -> Value {
    let kind = param.get("kind").and_then(Value::as_str).unwrap_or("");
    let is_flag = param
        .get("is_flag")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if kind == "option" && is_flag {
        return json!({ "type": "boolean" });
    }
    let param_type = param.get("type").unwrap_or(&Value::Null);
    let mut found = if let Some(choices) = param_type.get("choices").and_then(Value::as_array) {
        let strs: Vec<Value> = choices
            .iter()
            .map(|c| {
                Value::String(match c {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
            })
            .collect();
        json!({ "type": "string", "enum": strs })
    } else {
        match param_type.get("class").and_then(Value::as_str) {
            Some("IntParamType" | "IntRange") => json!({ "type": "integer" }),
            Some("FloatParamType" | "FloatRange") => json!({ "type": "number" }),
            Some("BoolParamType") => json!({ "type": "boolean" }),
            _ => json!({ "type": "string" }),
        }
    };
    let nargs = param.get("nargs").and_then(Value::as_i64).unwrap_or(1);
    let multiple = param
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if nargs == -1 || multiple {
        found = json!({ "type": "array", "items": found });
    }
    found
}

fn build_schema(raw_params: &[Value], destructive: bool) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for param in raw_params {
        let Some(name) = param.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mut prop = json_type(param);
        if let Some(help) = param
            .get("help")
            .and_then(Value::as_str)
            .filter(|h| !h.is_empty())
            && let Some(obj) = prop.as_object_mut()
        {
            obj.insert("description".to_string(), Value::String(help.to_string()));
        }
        properties.insert(name.to_string(), prop);
        if param
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            required.push(Value::String(name.to_string()));
        }
    }
    properties
        .entry("timeout_ms".to_string())
        .or_insert_with(|| {
            json!({
                "type": "integer",
                "minimum": 1,
                "description": "Request timeout in ms",
            })
        });
    properties.entry("dry_run".to_string()).or_insert_with(|| {
        json!({
            "type": "boolean",
            "description": "Return the planned payload, send nothing",
        })
    });
    if destructive {
        properties.insert(
            "confirm".to_string(),
            json!({
                "type": "boolean",
                "description": "Required: true to run this destructive command",
            }),
        );
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

fn walk_leaves(
    subcommands: &[Value],
    prefix: &[String],
    commands: &Map<String, Value>,
    out: &mut Vec<(Vec<String>, Value)>,
) {
    for sub in subcommands {
        let Some(name) = sub.as_str() else {
            continue;
        };
        let mut path = prefix.to_vec();
        path.push(name.to_string());
        let key = path.join(" ");
        let Some(rec) = commands.get(&key) else {
            continue;
        };
        let kind = rec.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind == "group" {
            if let Some(children) = rec.get("subcommands").and_then(Value::as_array) {
                walk_leaves(children, &path, commands, out);
            }
        } else {
            out.push((path, rec.clone()));
        }
    }
}

fn parse_param_spec(param: &Value) -> Option<ParamSpec> {
    let name = param.get("name")?.as_str()?.to_string();
    let kind = param.get("kind")?.as_str()?.to_string();
    let is_flag = param
        .get("is_flag")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let opts = param
        .get("opts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let secondary_opts = param
        .get("secondary_opts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let nargs = param.get("nargs").and_then(Value::as_i64).unwrap_or(1);
    let multiple = param
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(ParamSpec {
        name,
        kind,
        is_flag,
        opts,
        secondary_opts,
        nargs,
        multiple,
    })
}

pub fn build_tools(groups: Option<&BTreeSet<String>>, read_only: bool) -> Vec<ToolSpec> {
    let snapshot: Value =
        serde_json::from_str(COMMAND_SURFACE_SNAPSHOT).expect("valid command_surface_snapshot");
    let commands = snapshot
        .get("commands")
        .and_then(Value::as_object)
        .expect("commands object in snapshot");
    let root_subs = snapshot
        .get("root")
        .and_then(|r| r.get("subcommands"))
        .and_then(Value::as_array)
        .expect("root subcommands in snapshot");

    let mut side_effects: BTreeMap<&str, SideEffectKind> = BTreeMap::new();
    for desc in COMMAND_DESCRIPTORS {
        side_effects.insert(desc.command_name, desc.side_effect.kind);
    }

    let mut leaves = Vec::new();
    walk_leaves(root_subs, &[], commands, &mut leaves);

    let mut tools = Vec::new();
    for (path, record) in leaves {
        let name = path.join(" ");
        let Some(&kind) = side_effects.get(name.as_str()) else {
            continue;
        };
        if EXCLUDED_COMMANDS.contains(&name.as_str()) {
            continue;
        }
        let group = &path[0];
        if groups.is_none() && DEFAULT_EXCLUDED_GROUPS.contains(&group.as_str()) {
            continue;
        }
        if let Some(allowed) = groups
            && !allowed.contains(group.as_str())
        {
            continue;
        }
        if read_only && kind != SideEffectKind::Read {
            continue;
        }
        let raw_params: Vec<Value> = record
            .get("params")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|p| {
                        let name = p.get("name").and_then(Value::as_str);
                        name != Some("help")
                            // `confirm` is the only way to confirm a destructive tool call.
                            && !(name == Some("yes") && kind == SideEffectKind::Destructive)
                            && p.get("expose_value")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let help_raw = record
            .get("help")
            .and_then(Value::as_str)
            .filter(|h| !h.is_empty())
            .unwrap_or(&name);
        let description = help_raw.split("\n\n").next().unwrap_or(help_raw).trim();
        let params: Vec<ParamSpec> = raw_params.iter().filter_map(parse_param_spec).collect();
        let input_schema = build_schema(&raw_params, kind == SideEffectKind::Destructive);

        tools.push(ToolSpec {
            name: name.replace([' ', '-'], "_"),
            command: path,
            description: description.to_string(),
            side_effect: kind,
            input_schema,
            params,
        });
    }
    tools
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => dumps(other),
    }
}

pub fn command_argv(spec: &ToolSpec, arguments: &Map<String, Value>) -> Vec<String> {
    let mut options = Vec::new();
    let mut positionals = Vec::new();
    for param in &spec.params {
        if param.name == "dry_run" {
            continue;
        }
        let Some(value) = arguments.get(&param.name) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        if param.kind == "argument" {
            if param.nargs == -1 {
                if let Some(arr) = value.as_array() {
                    for item in arr {
                        positionals.push(value_text(item));
                    }
                } else {
                    positionals.push(value_text(value));
                }
            } else {
                positionals.push(value_text(value));
            }
            continue;
        }
        let Some(flag) = param.opts.iter().find(|opt| opt.starts_with("--")) else {
            continue;
        };
        if param.is_flag {
            if py_truthy(value) {
                options.push(flag.clone());
            } else if let Some(sec) = param.secondary_opts.first() {
                options.push(sec.clone());
            }
            continue;
        }
        if param.multiple {
            if let Some(arr) = value.as_array() {
                for item in arr {
                    options.push(flag.clone());
                    options.push(value_text(item));
                }
            } else {
                options.push(flag.clone());
                options.push(value_text(value));
            }
        } else {
            options.push(flag.clone());
            options.push(value_text(value));
        }
    }
    let mut argv = spec.command.clone();
    argv.extend(options);
    argv.push("--".to_string());
    argv.extend(positionals);
    argv
}

/// jsonschema's `is_type` for the types the tool schemas use.
fn schema_type_matches(value: &Value, expected: &str) -> bool {
    match expected {
        "boolean" => value.is_boolean(),
        "integer" => {
            value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|f| f.fract() == 0.0)
        }
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

/// One step of jsonschema's `error.path`; a position never mixes keys and indexes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum PathItem {
    Index(usize),
    Key(String),
}

struct SchemaError {
    path: Vec<PathItem>,
    type_mismatch: bool,
    message: String,
}

fn collect_value_errors(
    schema: &Value,
    value: &Value,
    path: &[PathItem],
    errors: &mut Vec<SchemaError>,
) {
    let type_mismatch = schema
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|expected| !schema_type_matches(value, expected));
    let Some(keywords) = schema.as_object() else {
        return;
    };
    for (keyword, rule) in keywords {
        let message = match keyword.as_str() {
            "type" if type_mismatch => Some(format!(
                "{} is not of type {}",
                py_value_repr(value),
                py_value_repr(rule)
            )),
            "enum"
                if rule
                    .as_array()
                    .is_some_and(|choices| !choices.contains(value)) =>
            {
                Some(format!(
                    "{} is not one of {}",
                    py_value_repr(value),
                    py_value_repr(rule)
                ))
            }
            "minimum" if value.is_number() && value.as_f64() < rule.as_f64() => Some(format!(
                "{} is less than the minimum of {}",
                py_value_repr(value),
                py_value_repr(rule)
            )),
            "maximum" if value.is_number() && value.as_f64() > rule.as_f64() => Some(format!(
                "{} is greater than the maximum of {}",
                py_value_repr(value),
                py_value_repr(rule)
            )),
            "items" => {
                for (index, item) in value.as_array().into_iter().flatten().enumerate() {
                    let item_path = [path, &[PathItem::Index(index)]].concat();
                    collect_value_errors(rule, item, &item_path, errors);
                }
                None
            }
            _ => None,
        };
        if let Some(message) = message {
            errors.push(SchemaError {
                path: path.to_vec(),
                type_mismatch,
                message,
            });
        }
    }
}

/// The message `jsonschema.validate` raises for tool arguments, which the Python MCP server checks before every call.
pub fn validate_arguments(schema: &Value, arguments: &Map<String, Value>) -> Result<(), String> {
    let mut errors = Vec::new();
    for (name, property_schema) in schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let Some(value) = arguments.get(name) {
            collect_value_errors(
                property_schema,
                value,
                &[PathItem::Key(name.clone())],
                &mut errors,
            );
        }
    }
    for name in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(name) = name.as_str().filter(|name| !arguments.contains_key(*name)) {
            errors.push(SchemaError {
                path: Vec::new(),
                type_mismatch: false,
                message: format!("{} is a required property", super::py_repr(name)),
            });
        }
    }
    // jsonschema's `best_match` takes the max of (shallowest path, greatest path, type mismatch); ties keep the first.
    let relevance = |error: &SchemaError| {
        (
            std::cmp::Reverse(error.path.len()),
            error.path.clone(),
            error.type_mismatch,
        )
    };
    let mut best: Option<SchemaError> = None;
    for error in errors {
        let better = best
            .as_ref()
            .is_none_or(|current| relevance(&error) > relevance(current));
        if better {
            best = Some(error);
        }
    }
    best.map_or(Ok(()), |error| Err(error.message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_valid_mcp_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    }

    #[test]
    fn every_public_command_has_one_tool_with_matching_annotations() {
        let all_groups = all_command_groups();
        let tools = build_tools(Some(&all_groups), false);
        let expected: BTreeSet<&str> = COMMAND_DESCRIPTORS
            .iter()
            .map(|d| d.command_name)
            .filter(|name| !EXCLUDED_COMMANDS.contains(name))
            .collect();
        let actual: BTreeSet<String> = tools.iter().map(|t| t.command.join(" ")).collect();
        let actual_refs: BTreeSet<&str> = actual.iter().map(String::as_str).collect();
        assert_eq!(actual_refs, expected);

        for spec in &tools {
            assert!(is_valid_mcp_name(&spec.name), "bad name: {}", spec.name);
            let ann = spec.annotations();
            assert_eq!(
                ann["readOnlyHint"].as_bool(),
                Some(spec.side_effect == SideEffectKind::Read)
            );
            assert_eq!(
                ann["destructiveHint"].as_bool(),
                Some(spec.side_effect == SideEffectKind::Destructive)
            );
            let has_confirm = spec
                .input_schema
                .get("properties")
                .and_then(|p| p.get("confirm"))
                .is_some();
            assert_eq!(has_confirm, spec.side_effect == SideEffectKind::Destructive);
            if has_confirm {
                assert!(spec.input_schema["properties"].get("yes").is_none());
                assert!(spec.params.iter().all(|p| p.name != "yes"), "{}", spec.name);
            }
        }
    }

    #[test]
    fn opening_a_set_is_destructive_and_gated_by_confirm() {
        let tools = build_tools(None, false);
        for name in ["live_set_open", "live_set_start"] {
            let spec = tools.iter().find(|t| t.name == name).unwrap();
            assert_eq!(spec.annotations()["destructiveHint"], true, "{name}");
            let properties = &spec.input_schema["properties"];
            assert_eq!(properties["confirm"]["type"], "boolean", "{name}");
            assert!(properties.get("yes").is_none(), "{name}");
            assert_eq!(properties["recover"]["type"], "boolean", "{name}");
        }
    }

    #[test]
    fn streaming_commands_are_not_tools() {
        let tools = build_tools(Some(&all_command_groups()), false);
        for name in ["batch_stream", "session_events", "session_watch"] {
            assert!(tools.iter().all(|t| t.name != name), "{name}");
        }
    }

    #[test]
    fn default_groups_and_read_only_filter() {
        let default = build_tools(None, false);
        for spec in &default {
            assert!(!DEFAULT_EXCLUDED_GROUPS.contains(&spec.command[0].as_str()));
        }
        let read_only = build_tools(None, true);
        assert!(!read_only.is_empty());
        assert!(
            read_only
                .iter()
                .all(|s| s.side_effect == SideEffectKind::Read)
        );

        let lom_only = BTreeSet::from(["lom".to_string()]);
        let lom_tools = build_tools(Some(&lom_only), false);
        assert!(!lom_tools.is_empty());
        assert!(lom_tools.iter().all(|s| s.command[0] == "lom"));
    }

    #[test]
    fn schemas_follow_click_types() {
        let all_groups = all_command_groups();
        let tools: BTreeMap<String, ToolSpec> = build_tools(Some(&all_groups), false)
            .into_iter()
            .map(|s| (s.name.clone(), s))
            .collect();

        let volume = &tools["track_volume_set"].input_schema;
        assert_eq!(volume["properties"]["value"]["type"], "number");
        assert!(
            volume["required"]
                .as_array()
                .unwrap()
                .contains(&json!("value"))
        );

        let lom_call = &tools["lom_call"].input_schema["properties"];
        assert_eq!(lom_call["args"]["type"], "array");
        assert_eq!(lom_call["track"]["type"], "integer");

        assert_eq!(
            tools["clip_delete"].input_schema["required"],
            json!(["track", "clip"])
        );
    }

    #[test]
    fn command_argv_formats_options_flags_and_positionals() {
        let all_groups = all_command_groups();
        let tools: BTreeMap<String, ToolSpec> = build_tools(Some(&all_groups), false)
            .into_iter()
            .map(|s| (s.name.clone(), s))
            .collect();

        let args = serde_json::from_value::<Map<String, Value>>(json!({
            "kind": "song",
            "method": "scrub_by",
            "args": ["-2"]
        }))
        .unwrap();
        assert_eq!(
            command_argv(&tools["lom_call"], &args),
            vec!["lom", "call", "--", "song", "scrub_by", "-2"]
        );

        let args = serde_json::from_value::<Map<String, Value>>(json!({
            "project": "a.als",
            "dry_run": true
        }))
        .unwrap();
        let argv = command_argv(&tools["remix_apply"], &args);
        assert!(!argv.contains(&"--dry-run".to_string()));
        assert_eq!(argv, vec!["remix", "apply", "--project", "a.als", "--"]);

        let args = serde_json::from_value::<Map<String, Value>>(json!({
            "track": 0,
            "clip": 1,
            "uri": "foo",
            "import_length": false
        }))
        .unwrap();
        let argv = command_argv(&tools["clip_notes_import_browser"], &args);
        assert!(argv.contains(&"--no-import-length".to_string()));
    }
}
