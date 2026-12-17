//! Read and fill the parameter slots that Live's Configure uses for a plug-in device, as in
//! `src/ableton_cli/liveset/ops/plugin_params.py`.
//!
//! A plug-in device keeps a fixed `ParameterList`: 128 `PluginFloatParameter` slots for VST2
//! and VST3, plus 128 `PluginEnumParameter` slots for Audio Units. A free slot has `ParameterId`
//! -1. Configure writes the plug-in's parameter ID, its name and the next `VisualIndex` into a
//! free slot; the slot's existing `AutomationTarget` makes it automatable.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::model::{
    format_py_g_precision, parse_int, require, require_value, schema_unsupported,
};
use super::super::plugin_scan::{
    PluginParameter, Vst2Export, Vst2Preset, au_preset_codes, hex_decode, load_failed, parse_fxp,
    parse_vstpreset, require_macos, scan_au, scan_vst2, scan_vst3,
};
use super::super::plugins_db::{plugin_module_known, vst3_module_path};
use super::super::xml::XmlNode;
use super::automation::{
    AutomationScope, OwnerRef, resolve_owner, top_level_device, top_level_device_mut,
};

pub const FLOAT_SLOT: &str = "PluginFloatParameter";
pub const ENUM_SLOT: &str = "PluginEnumParameter";
const PARAMS_HINT: &str =
    "Pass a parameter ID or exact name from 'set plugins params --available'.";
const VST2_BANK_CHUNK: i64 = i32::from_be_bytes(*b"FBCh") as i64;
const VST2_PROGRAM_CHUNK: i64 = i32::from_be_bytes(*b"FPCh") as i64;
const VST2_LITTLE_ENDIAN: &str = "2";

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

pub struct PluginIdentity {
    pub format: &'static str,
    pub name: String,
    pub class_id: Option<[u8; 16]>,
    pub module: Option<String>,
    pub unique_id: Option<i64>,
    pub component: Option<(u32, u32, u32)>,
    /// The VST2 chunk or AU class info saved in the set.
    pub state: Option<Vec<u8>>,
    /// False for a VST2 program chunk, which loads into the current program.
    pub bank: bool,
    /// VST2 parameter values saved in the set when the plug-in does not use chunks.
    pub values: Option<Vec<f64>>,
}

impl PluginIdentity {
    fn new(format: &'static str, name: &str) -> Self {
        Self {
            format,
            name: name.to_string(),
            class_id: None,
            module: None,
            unique_id: None,
            component: None,
            state: None,
            bank: true,
            values: None,
        }
    }
}

pub fn plugin_device(owner: &XmlNode, device_index: i64) -> Result<&XmlNode, Stop> {
    let device = top_level_device(owner, device_index)?;
    if !matches!(device.tag.as_str(), "PluginDevice" | "AuPluginDevice") {
        return Err(invalid(
            format!("device {device_index} is a {}, not a plug-in", device.tag),
            "Pick a VST2, VST3 or Audio Unit device index from 'set inspect'.",
        ));
    }
    Ok(device)
}

fn int_value(
    doc: &LiveSetDocument,
    parent: &XmlNode,
    path: &str,
    where_: &str,
) -> Result<i64, Stop> {
    let raw = require_value(doc, parent, path, where_)?;
    parse_int(doc, raw, &format!("{where_}/{path}"))
}

fn buffer(doc: &LiveSetDocument, preset: &XmlNode, where_: &str) -> Result<Vec<u8>, Stop> {
    let element = require(doc, preset, "Buffer", where_)?;
    let joined: String = element
        .text
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    hex_decode(&joined)
        .ok_or_else(|| schema_unsupported(doc, &format!("{where_}/Buffer"), "Buffer is not hex"))
}

fn vst2_state(
    doc: &LiveSetDocument,
    info: &XmlNode,
    where_: &str,
    identity: &mut PluginIdentity,
) -> Result<(), Stop> {
    let Some(preset) = info.find("Preset/VstPreset") else {
        return Ok(());
    };
    let where_ = format!("{where_}/Preset/VstPreset");
    let kind = int_value(doc, preset, "Type", &where_)?;
    let data = buffer(doc, preset, &where_)?;
    if kind == VST2_BANK_CHUNK || kind == VST2_PROGRAM_CHUNK {
        identity.state = Some(data);
        identity.bank = kind == VST2_BANK_CHUNK;
        return Ok(());
    }
    let Ok(count) = usize::try_from(int_value(doc, preset, "ParameterCount", &where_)?) else {
        return Err(schema_unsupported(
            doc,
            &format!("{where_}/ParameterCount"),
            "ParameterCount is negative",
        ));
    };
    let little =
        preset.child("ByteOrder").and_then(|el| el.get("Value")) == Some(VST2_LITTLE_ENDIAN);
    let Some(needed) = count.checked_mul(4).filter(|&needed| needed <= data.len()) else {
        return Err(schema_unsupported(
            doc,
            &format!("{where_}/Buffer"),
            "Buffer is shorter than its parameters",
        ));
    };
    let values = data[data.len() - needed..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&bytes| {
            f64::from(if little {
                f32::from_le_bytes(bytes)
            } else {
                f32::from_be_bytes(bytes)
            })
        })
        .collect();
    identity.values = Some(values);
    Ok(())
}

pub fn plugin_identity(doc: &LiveSetDocument, device: &XmlNode) -> Result<PluginIdentity, Stop> {
    let info = require(doc, device, "PluginDesc/*", &device.tag)?;
    let where_ = format!("{}/PluginDesc/{}", device.tag, info.tag);
    match info.tag.as_str() {
        "Vst3PluginInfo" => {
            let mut class_id = [0u8; 16];
            for (i, bytes) in class_id.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let field = int_value(doc, info, &format!("Uid/Fields.{i}"), &where_)?;
                *bytes = ((field & 0xFFFF_FFFF) as u32).to_be_bytes();
            }
            let mut identity =
                PluginIdentity::new("vst3", require_value(doc, info, "Name", &where_)?);
            identity.class_id = Some(class_id);
            Ok(identity)
        }
        "VstPluginInfo" => {
            let mut identity =
                PluginIdentity::new("vst2", require_value(doc, info, "PlugName", &where_)?);
            identity.module = Some(pystr::path_str(require_value(doc, info, "Path", &where_)?));
            identity.unique_id = Some(int_value(doc, info, "UniqueId", &where_)?);
            vst2_state(doc, info, &where_, &mut identity)?;
            Ok(identity)
        }
        "AuPluginInfo" => {
            let mut codes = [0u32; 3];
            for (code, tag) in
                codes
                    .iter_mut()
                    .zip(["ComponentType", "ComponentSubType", "ComponentManufacturer"])
            {
                *code = (int_value(doc, info, tag, &where_)? & 0xFFFF_FFFF) as u32;
            }
            let mut identity =
                PluginIdentity::new("au", require_value(doc, info, "Name", &where_)?);
            identity.component = Some((codes[0], codes[1], codes[2]));
            if let Some(preset) = info.find("Preset/AuPreset") {
                identity.state = Some(buffer(doc, preset, &format!("{where_}/Preset/AuPreset"))?);
            }
            Ok(identity)
        }
        other => Err(invalid(
            format!("unsupported plug-in format {other}"),
            "Only VST2, VST3 and Audio Unit devices have configurable parameters.",
        )),
    }
}

fn vst2_folders() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/Library/Audio/Plug-Ins/VST")];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Library/Audio/Plug-Ins/VST"));
    }
    roots
        .into_iter()
        .map(|root| std::fs::canonicalize(&root).unwrap_or(root))
        .collect()
}

/// A VST2 bundle runs inside this process, so only load one Live would load too.
pub fn require_loadable_vst2(module: &str, db: Option<&str>) -> Result<(), Stop> {
    require_macos()?;
    let path_details = || output::object(json!({ "path": module }));
    let Ok(resolved) = std::fs::canonicalize(module) else {
        return Err(load_failed(
            format!("VST2 plug-in not found: {module}"),
            path_details(),
        ));
    };
    let is_vst = resolved
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vst"));
    if is_vst
        && (vst2_folders().iter().any(|root| resolved.starts_with(root))
            || plugin_module_known(db, &[module, &resolved.to_string_lossy()])?)
    {
        return Ok(());
    }
    Err(AppError::with_code(
        "PLUGIN_LOAD_FAILED",
        format!("Refusing to load {module}: not a .vst bundle in a VST folder or Live's database"),
        Some(
            "Install the plug-in in /Library/Audio/Plug-Ins/VST or ~/Library/Audio/Plug-Ins/VST \
             and let Live scan it, then retry."
                .to_string(),
        ),
        ExitCode::ExecutionFailed,
        Some(path_details()),
    )
    .into())
}

pub fn scan_plugin(
    identity: &PluginIdentity,
    db: Option<&str>,
) -> Result<Vec<PluginParameter>, Stop> {
    require_macos()?;
    if let Some(class_id) = &identity.class_id {
        let Some(module) = vst3_module_path(db, class_id)? else {
            let hexed: String = class_id.iter().map(|b| format!("{b:02x}")).collect();
            return Err(load_failed(
                format!(
                    "VST3 plug-in {} is not in Live's plug-in database",
                    pystr::repr_str(&identity.name)
                ),
                output::object(json!({ "class_id": hexed })),
            ));
        };
        return scan_vst3(&module, class_id);
    }
    if let (Some(module), Some(unique_id)) = (&identity.module, identity.unique_id) {
        require_loadable_vst2(module, db)?;
        let preset = identity.state.as_ref().map(|chunk| Vst2Preset {
            unique_id,
            name: String::new(),
            chunk: Some(chunk.clone()),
            bank: identity.bank,
            values: None,
        });
        let (mut scanned, _) = scan_vst2(module, unique_id, preset.as_ref(), None)?;
        if let Some(values) = &identity.values {
            for parameter in &mut scanned {
                if let Some(value) = usize::try_from(parameter.id)
                    .ok()
                    .and_then(|i| values.get(i))
                {
                    parameter.value = Some(*value);
                }
            }
        }
        return Ok(scanned);
    }
    let component = identity.component.ok_or(Stop::Fallback)?;
    Ok(scan_au(component, identity.state.as_deref(), false)?.0)
}

/// Indices of the Configure slots in the device's `ParameterList`, with integer IDs checked.
fn slots(doc: &LiveSetDocument, device: &XmlNode) -> Result<Vec<usize>, Stop> {
    let list = require(doc, device, "ParameterList", &device.tag)?;
    let mut out = Vec::new();
    for (index, slot) in list.children.iter().enumerate() {
        if slot.tag != FLOAT_SLOT && slot.tag != ENUM_SLOT {
            continue;
        }
        require_value(doc, slot, "ParameterName", &slot.tag)?;
        for tag in ["ParameterId", "VisualIndex"] {
            int_value(doc, slot, tag, &slot.tag)?;
        }
        out.push(index);
    }
    Ok(out)
}

fn value_int(slot: &XmlNode, tag: &str) -> Option<i64> {
    match pystr::parse_int(slot.child(tag)?.get("Value")?) {
        pystr::IntParse::Value(v) => Some(v),
        _ => None,
    }
}

// `slots` checked both values, so the defaults are never used.
fn slot_id(slot: &XmlNode) -> i64 {
    value_int(slot, "ParameterId").unwrap_or(-1)
}

fn visual_index(slot: &XmlNode) -> i64 {
    value_int(slot, "VisualIndex").unwrap_or(0)
}

fn configured(list: &XmlNode, indices: &[usize]) -> Vec<usize> {
    let mut out: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|&i| slot_id(&list.children[i]) != -1)
        .collect();
    out.sort_by_key(|&i| visual_index(&list.children[i]));
    out
}

fn free(list: &XmlNode, indices: &[usize], kind: &str) -> Vec<usize> {
    indices
        .iter()
        .copied()
        .filter(|&i| list.children[i].tag == kind && slot_id(&list.children[i]) == -1)
        .collect()
}

fn slot_payload(slot: &XmlNode, device_index: i64) -> Value {
    let parameter_id = slot_id(slot);
    json!({
        "id": parameter_id,
        "name": slot.child("ParameterName").and_then(|el| el.get("Value")),
        "kind": if slot.tag == ENUM_SLOT { "enum" } else { "float" },
        "visual_index": visual_index(slot),
        "target": format!("device.{device_index}.param.{parameter_id}"),
    })
}

fn device_payload(device_index: i64, identity: &PluginIdentity) -> Value {
    json!({ "index": device_index, "format": identity.format, "name": identity.name })
}

fn free_counts(list: &XmlNode, indices: &[usize]) -> Value {
    json!({
        "float": free(list, indices, FLOAT_SLOT).len(),
        "enum": free(list, indices, ENUM_SLOT).len(),
    })
}

fn param_list(device: &XmlNode) -> Result<&XmlNode, Stop> {
    // `slots` already required ParameterList.
    device.child("ParameterList").ok_or(Stop::Fallback)
}

fn param_list_mut(
    doc: &mut LiveSetDocument,
    owner: OwnerRef,
    device_index: i64,
) -> Result<&mut XmlNode, Stop> {
    top_level_device_mut(owner.get_mut(doc), device_index)
        .and_then(|device| device.child_mut("ParameterList"))
        .ok_or(Stop::Fallback)
}

pub fn list_plugin_parameters(
    doc: &LiveSetDocument,
    scope: &AutomationScope,
    device_index: i64,
    available: bool,
    db: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let (owner_ref, scope_payload) = resolve_owner(doc, scope)?;
    let device = plugin_device(owner_ref.get(doc), device_index)?;
    let identity = plugin_identity(doc, device)?;
    let indices = slots(doc, device)?;
    let list = param_list(device)?;
    let configured_slots = configured(list, &indices);
    let configured_ids: HashSet<i64> = configured_slots
        .iter()
        .map(|&i| slot_id(&list.children[i]))
        .collect();
    let configured_payload: Vec<Value> = configured_slots
        .iter()
        .map(|&i| slot_payload(&list.children[i], device_index))
        .collect();
    let available_payload = if available {
        let items: Vec<Value> = scan_plugin(&identity, db)?
            .iter()
            .map(|parameter| {
                let mut map = parameter.to_map();
                map.insert(
                    "configured".into(),
                    json!(configured_ids.contains(&parameter.id)),
                );
                Value::Object(map)
            })
            .collect();
        Value::Array(items)
    } else {
        Value::Null
    };
    Ok(output::object(json!({
        "path": doc.path_str,
        "scope": scope_payload,
        "device": device_payload(device_index, &identity),
        "free_slots": free_counts(list, &indices),
        "configured": configured_payload,
        "available": available_payload,
    })))
}

fn resolve<'a>(
    selector: &str,
    parameters: &'a [PluginParameter],
) -> Result<&'a PluginParameter, Stop> {
    let numeric = !selector.is_empty() && selector.bytes().all(|b| b.is_ascii_digit());
    let matches: Vec<&PluginParameter> = if numeric {
        // An ID beyond i64 matches no parameter.
        selector.parse::<i64>().map_or_else(
            |_| Vec::new(),
            |id| parameters.iter().filter(|p| p.id == id).collect(),
        )
    } else {
        let exact: Vec<&PluginParameter> =
            parameters.iter().filter(|p| p.name == selector).collect();
        if exact.is_empty() {
            let folded = pystr::casefold(selector);
            parameters
                .iter()
                .filter(|p| pystr::casefold(&p.name) == folded)
                .collect()
        } else {
            exact
        }
    };
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(invalid(
            format!(
                "the plug-in has no automatable parameter {}",
                pystr::repr_str(selector)
            ),
            PARAMS_HINT,
        )),
        _ => Err(AppError::with_code(
            "INVALID_ARGUMENT",
            format!("parameter name {} is ambiguous", pystr::repr_str(selector)),
            Some(PARAMS_HINT.to_string()),
            ExitCode::InvalidArgument,
            Some(output::object(
                json!({ "ids": matches.iter().map(|p| p.id).collect::<Vec<_>>() }),
            )),
        )
        .into()),
    }
}

fn manual_text(enum_slot: bool, value: f64) -> String {
    if enum_slot {
        (value.trunc() as i64).to_string()
    } else {
        format_py_g_precision(value, 10)
    }
}

fn set_value(node: &mut XmlNode, path: &str, value: &str) {
    if let Some(el) = node.find_mut(path) {
        el.set("Value", value);
    }
}

fn fill(slot: &mut XmlNode, parameter: &PluginParameter, visual: i64) {
    set_value(slot, "ParameterName", &parameter.name);
    set_value(slot, "ParameterId", &parameter.id.to_string());
    set_value(slot, "VisualIndex", &visual.to_string());
    let enum_slot = slot.tag == ENUM_SLOT;
    if let Some(value) = parameter.value {
        set_value(
            slot,
            "ParameterValue/Manual",
            &manual_text(enum_slot, value),
        );
    }
    if enum_slot {
        let count = parameter
            .item_count
            .map_or("None".to_string(), |c| c.to_string());
        set_value(slot, "LastItemCount", &count);
        return;
    }
    set_value(slot, "LastUserRange/First", "0");
    set_value(slot, "LastUserRange/Last", "1");
}

pub fn configure_plugin_parameters(
    doc: &mut LiveSetDocument,
    scope: &AutomationScope,
    device_index: i64,
    selectors: &[String],
    db: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let (owner_ref, scope_payload) = resolve_owner(doc, scope)?;
    let device = plugin_device(owner_ref.get(doc), device_index)?;
    let identity = plugin_identity(doc, device)?;
    let indices = slots(doc, device)?;
    let scanned = scan_plugin(&identity, db)?;
    let mut wanted: Vec<&PluginParameter> = Vec::new();
    for selector in selectors {
        let parameter = resolve(selector, &scanned)?;
        if !wanted.contains(&parameter) {
            wanted.push(parameter);
        }
    }
    let list = param_list(device)?;
    let configured_slots = configured(list, &indices);
    let used: HashSet<i64> = configured_slots
        .iter()
        .map(|&i| slot_id(&list.children[i]))
        .collect();
    let first_visual = 1 + configured_slots
        .iter()
        .map(|&i| visual_index(&list.children[i]))
        .max()
        .unwrap_or(-1);
    // Pick every slot before writing, so running out of slots leaves the set untouched.
    let mut free_float = free(list, &indices, FLOAT_SLOT).into_iter();
    let mut free_enum = free(list, &indices, ENUM_SLOT).into_iter();
    let mut plan = Vec::new();
    for parameter in wanted.iter().filter(|p| !used.contains(&p.id)) {
        let enum_slot = identity.format == "au" && parameter.item_count.is_some();
        let next = if enum_slot {
            free_enum.next()
        } else {
            free_float.next()
        };
        let Some(slot) = next else {
            return Err(invalid(
                format!(
                    "no free {} parameter slot left for {}",
                    if enum_slot { "enum" } else { "float" },
                    pystr::repr_str(&parameter.name)
                ),
                "Live keeps at most 128 configured parameters of each kind per device.",
            ));
        };
        plan.push((slot, *parameter));
    }
    let already: Vec<Value> = wanted
        .iter()
        .filter(|p| used.contains(&p.id))
        .map(|p| Value::Object(p.to_map()))
        .collect();
    let list = param_list_mut(doc, owner_ref, device_index)?;
    let mut added = Vec::new();
    for ((slot, parameter), visual) in plan.into_iter().zip(first_visual..) {
        fill(&mut list.children[slot], parameter, visual);
        added.push(slot_payload(&list.children[slot], device_index));
    }
    Ok(output::object(json!({
        "scope": scope_payload,
        "device": device_payload(device_index, &identity),
        "added": added,
        "already_configured": already,
        "free_slots": free_counts(list, &indices),
    })))
}

/// Write `data` as Live does: 80 hex digits per line, keeping the element's indentation.
fn set_hex(element: &mut XmlNode, data: &[u8]) {
    let text = element.text.clone().unwrap_or_default();
    let body = text.trim();
    let lead = if body.is_empty() {
        "\n".to_string()
    } else {
        text[..text.find(body).unwrap_or(0)].to_string()
    };
    let tail = &text[text.trim_end().len()..];
    let hexed: String = data.iter().map(|b| format!("{b:02X}")).collect();
    let lines: Vec<&str> = hexed
        .as_bytes()
        .chunks(80)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect();
    element.text = Some(format!("{lead}{}{tail}", lines.join(&lead)));
}

fn preset_mismatch(message: impl Into<String>) -> Stop {
    invalid(
        message,
        "Pass a preset saved by the same plug-in and format as the device.",
    )
}

fn py_optional_int(value: Option<i64>) -> String {
    value.map_or("None".to_string(), |v| v.to_string())
}

fn au_preset_matches(identity: &PluginIdentity, data: &[u8]) -> Result<(), Stop> {
    let not_plist = || preset_mismatch("not an Audio Unit preset: the file is not a property list");
    // Only the XML and binary formats plistlib reads; CoreFoundation would also take OpenStep text.
    let body = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    if ![&b"bplist00"[..], b"<?xml", b"<plist"]
        .iter()
        .any(|prefix| body.starts_with(prefix))
    {
        return Err(not_plist());
    }
    let codes = au_preset_codes(data).map_err(|_| not_plist())?;
    let (t, s, m) = identity.component.ok_or(Stop::Fallback)?;
    if codes != [Some(i64::from(t)), Some(i64::from(s)), Some(i64::from(m))] {
        // Python formats the codes tuple inside the parentheses.
        return Err(preset_mismatch(format!(
            "the preset belongs to another Audio Unit (({}, {}, {}))",
            py_optional_int(codes[0]),
            py_optional_int(codes[1]),
            py_optional_int(codes[2])
        )));
    }
    Ok(())
}

pub fn load_plugin_preset(
    doc: &mut LiveSetDocument,
    scope: &AutomationScope,
    device_index: i64,
    preset_path: &str,
    db: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let (owner_ref, scope_payload) = resolve_owner(doc, scope)?;
    let device = plugin_device(owner_ref.get(doc), device_index)?;
    let identity = plugin_identity(doc, device)?;
    let indices = slots(doc, device)?;
    let configured_slots = configured(param_list(device)?, &indices);
    let path = Path::new(preset_path);
    if !path.is_file() {
        return Err(invalid(
            format!("Preset file not found: {preset_path}"),
            "Pass an existing preset file.",
        ));
    }
    let data = std::fs::read(path).map_err(|_| Stop::Fallback)?;
    let info = require(doc, device, "PluginDesc/*", &device.tag)?;
    let (preset_tag, short_tag) = match identity.format {
        "vst3" => ("Preset/Vst3Preset", "Vst3Preset"),
        "vst2" => ("Preset/VstPreset", "VstPreset"),
        _ => ("Preset/AuPreset", "AuPreset"),
    };
    let preset = require(doc, info, preset_tag, &info.tag)?;
    let mut values: Vec<PluginParameter> = Vec::new();
    // (child tag, bytes) written only after every check passed.
    let mut writes: Vec<(&str, Vec<u8>)> = Vec::new();
    let mut params_export = false;
    match identity.format {
        "vst3" => {
            let parsed = parse_vstpreset(&data)?;
            if identity.class_id.as_ref().map(|id| id.as_slice())
                != Some(parsed.class_id.as_slice())
            {
                return Err(preset_mismatch(
                    "the preset belongs to another VST3 plug-in",
                ));
            }
            for tag in ["ProcessorState", "ControllerState"] {
                require(doc, preset, tag, short_tag)?;
            }
            writes.push(("ProcessorState", parsed.component));
            writes.push(("ControllerState", parsed.controller.unwrap_or_default()));
        }
        "vst2" => {
            let parsed = parse_fxp(&data)?;
            if Some(parsed.unique_id) != identity.unique_id {
                return Err(preset_mismatch(
                    "the preset belongs to another VST2 plug-in",
                ));
            }
            let export = match int_value(doc, preset, "Type", short_tag)? {
                VST2_BANK_CHUNK => Vst2Export::BankChunk,
                VST2_PROGRAM_CHUNK => Vst2Export::ProgramChunk,
                _ => Vst2Export::Params,
            };
            require(doc, preset, "Buffer", short_tag)?;
            let module = identity.module.as_deref().ok_or(Stop::Fallback)?;
            let unique_id = identity.unique_id.ok_or(Stop::Fallback)?;
            require_loadable_vst2(module, db)?;
            let (scanned, state) = scan_vst2(module, unique_id, Some(&parsed), Some(export))?;
            writes.push(("Buffer", state.ok_or(Stop::Fallback)?));
            params_export = export == Vst2Export::Params;
            values = scanned;
        }
        _ => {
            au_preset_matches(&identity, &data)?;
            require(doc, preset, "Buffer", short_tag)?;
            let component = identity.component.ok_or(Stop::Fallback)?;
            let (scanned, state) = scan_au(component, Some(&data), true)?;
            writes.push(("Buffer", state.ok_or(Stop::Fallback)?));
            values = scanned;
        }
    }
    let by_id: HashMap<i64, Option<f64>> = values.iter().map(|p| (p.id, p.value)).collect();
    let stem = path
        .file_stem()
        .map_or(String::new(), |s| s.to_string_lossy().into_owned());

    let device =
        top_level_device_mut(owner_ref.get_mut(doc), device_index).ok_or(Stop::Fallback)?;
    let preset = device
        .find_mut(&format!("PluginDesc/*/{preset_tag}"))
        .ok_or(Stop::Fallback)?;
    for (tag, payload) in &writes {
        set_hex(preset.child_mut(tag).ok_or(Stop::Fallback)?, payload);
    }
    if params_export {
        // The buffer now holds little-endian floats, one per parameter.
        set_value(preset, "ByteOrder", VST2_LITTLE_ENDIAN);
        set_value(preset, "ParameterCount", &values.len().to_string());
    }
    set_value(preset, "Name", &stem);
    let list = device.child_mut("ParameterList").ok_or(Stop::Fallback)?;
    let mut updated = 0;
    for index in configured_slots {
        let slot = &mut list.children[index];
        let Some(Some(value)) = by_id.get(&slot_id(slot)).copied() else {
            continue;
        };
        let enum_slot = slot.tag == ENUM_SLOT;
        let Some(manual) = slot.find_mut("ParameterValue/Manual") else {
            continue;
        };
        manual.set("Value", manual_text(enum_slot, value));
        updated += 1;
    }
    Ok(output::object(json!({
        "scope": scope_payload,
        "device": device_payload(device_index, &identity),
        "preset": preset_path,
        "updated_parameters": updated,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liveset::document::from_xml;
    use crate::liveset::plugin_scan::vstpreset_bytes;

    fn failure<T>(result: Result<T, Stop>) -> (String, String) {
        match result {
            Err(Stop::Error(e)) => (e.code.to_string(), e.message.clone()),
            Err(Stop::Fallback) => panic!("unexpected fallback"),
            Ok(_) => panic!("expected an error"),
        }
    }

    const VST3_INFO: &str = concat!(
        r#"<Vst3PluginInfo Id="0"><Name Value="Serum"/><Uid><Fields.0 Value="1448301656"/>"#,
        r#"<Fields.1 Value="1718835315"/><Fields.2 Value="1701999981"/><Fields.3 Value="0"/>"#,
        r#"</Uid><Preset><Vst3Preset Id="0"><ProcessorState>"#,
        "\n\t\t\t\t\t\tAA\n\t\t\t\t\t",
        r#"</ProcessorState><ControllerState /><Name Value="Old"/></Vst3Preset></Preset>"#,
        r#"</Vst3PluginInfo>"#,
    );

    fn slot(tag: &str, id: i64, visual: i64) -> String {
        format!(
            r#"<{tag} Id="0"><ParameterName Value="P{id}"/><ParameterId Value="{id}"/><VisualIndex Value="{visual}"/><ParameterValue><Manual Value="0.5"/></ParameterValue></{tag}>"#
        )
    }

    fn plugin_set(device: &str, info: &str, slots: &str) -> LiveSetDocument {
        from_xml(&format!(
            r#"<Ableton><LiveSet><Tracks><MidiTrack Id="10"><Name><EffectiveName Value="Synth"/><UserName Value=""/></Name><DeviceChain><DeviceChain><Devices><{device} Id="0"><PluginDesc>{info}</PluginDesc><ParameterList>{slots}</ParameterList></{device}></Devices></DeviceChain></DeviceChain></MidiTrack></Tracks></LiveSet></Ableton>"#
        ))
    }

    fn vst3_set() -> LiveSetDocument {
        let slots = [
            slot(FLOAT_SLOT, 45, 1),
            slot(FLOAT_SLOT, 7, 0),
            slot(FLOAT_SLOT, -1, 1073741823),
        ]
        .concat();
        plugin_set("PluginDevice", VST3_INFO, &slots)
    }

    fn vst2_info(path: &str, kind: &[u8; 4], count: &str) -> String {
        format!(
            r#"<VstPluginInfo Id="0"><PlugName Value="Synth"/><Path Value="{path}"/><UniqueId Value="42"/><Preset><VstPreset Id="0"><Type Value="{}"/><ParameterCount Value="{count}"/><ByteOrder Value="2"/><Buffer>6E616D65{}000080400000403F</Buffer></VstPreset></Preset></VstPluginInfo>"#,
            i32::from_be_bytes(*kind),
            "00".repeat(24)
        )
    }

    fn track() -> AutomationScope {
        AutomationScope::Track {
            index: Some(0),
            name: None,
        }
    }

    fn owner(doc: &LiveSetDocument) -> &XmlNode {
        resolve_owner(doc, &track()).ok().unwrap().0.get(doc)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-plugin-params-{name}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn set_hex_keeps_indentation_and_wraps_at_80_digits() {
        let mut node = XmlNode::new("Buffer");
        node.text = Some("\n\t\t\tABCD\n\t\t".to_string());
        set_hex(&mut node, &[0xab; 41]);
        let text = node.text.unwrap();
        assert_eq!(text, format!("\n\t\t\t{}\n\t\t\tAB\n\t\t", "AB".repeat(40)));

        let mut empty = XmlNode::new("Buffer");
        set_hex(&mut empty, &[1]);
        assert_eq!(empty.text.as_deref(), Some("\n01"));
    }

    #[test]
    fn resolve_matches_id_then_exact_then_case_insensitive_name() {
        let p = |id, name: &str| PluginParameter {
            id,
            name: name.to_string(),
            item_count: None,
            value: None,
        };
        let params = vec![
            p(0, "MasterVol"),
            p(45, "Fil Cutoff"),
            p(8, "Dup"),
            p(9, "Dup"),
            p(10, "Straße"),
        ];
        assert_eq!(resolve("45", &params).ok().unwrap().id, 45);
        assert_eq!(resolve("fil cutoff", &params).ok().unwrap().id, 45);
        assert_eq!(resolve("STRASSE", &params).ok().unwrap().id, 10);
        match resolve("Dup", &params) {
            Err(Stop::Error(e)) => assert_eq!(e.message, "parameter name 'Dup' is ambiguous"),
            _ => panic!("expected ambiguity"),
        }
        assert!(resolve("77", &params).is_err());
        assert_eq!(
            failure(resolve("99999999999999999999", &params)),
            (
                "INVALID_ARGUMENT".to_string(),
                "the plug-in has no automatable parameter '99999999999999999999'".to_string()
            )
        );
        assert_eq!(failure(resolve("²", &params)).0, "INVALID_ARGUMENT");
    }

    #[test]
    fn plugin_identity_reads_each_format() {
        let doc = vst3_set();
        let device = plugin_device(owner(&doc), 0).ok().unwrap();
        let identity = plugin_identity(&doc, device).ok().unwrap();
        assert_eq!(identity.format, "vst3");
        assert_eq!(&identity.class_id.unwrap()[..4], b"VSTX");

        let doc = plugin_set("PluginDevice", &vst2_info("/x/Synth.vst", b"FxBk", "2"), "");
        let device = plugin_device(owner(&doc), 0).ok().unwrap();
        let identity = plugin_identity(&doc, device).ok().unwrap();
        assert_eq!(identity.unique_id, Some(42));
        assert_eq!(identity.values, Some(vec![4.0, 0.75]));
        assert!(identity.state.is_none());

        let doc = plugin_set("PluginDevice", &vst2_info("/x/Synth.vst", b"FPCh", "2"), "");
        let device = plugin_device(owner(&doc), 0).ok().unwrap();
        let identity = plugin_identity(&doc, device).ok().unwrap();
        assert!(!identity.bank);
        assert_eq!(identity.state.map(|state| state.len()), Some(36));

        let au = r#"<AuPluginInfo Id="0"><Name Value="Dyn"/><ComponentType Value="1635083896"/><ComponentSubType Value="1684237680"/><ComponentManufacturer Value="1634758764"/></AuPluginInfo>"#;
        let doc = plugin_set("AuPluginDevice", au, "");
        let device = plugin_device(owner(&doc), 0).ok().unwrap();
        let identity = plugin_identity(&doc, device).ok().unwrap();
        assert_eq!(
            identity.component,
            Some((1635083896, 1684237680, 1634758764))
        );
    }

    #[test]
    fn vst2_state_rejects_negative_and_overflowing_counts() {
        for (count, message) in [
            ("-1", "ParameterCount is negative"),
            (
                "4611686018427387904",
                "Buffer is shorter than its parameters",
            ),
            ("10", "Buffer is shorter than its parameters"),
        ] {
            let doc = plugin_set(
                "PluginDevice",
                &vst2_info("/x/Synth.vst", b"FxBk", count),
                "",
            );
            let device = plugin_device(owner(&doc), 0).ok().unwrap();
            let (code, text) = failure(plugin_identity(&doc, device));
            assert_eq!(code, "SET_SCHEMA_UNSUPPORTED");
            assert!(text.ends_with(message), "{text}");
        }
    }

    #[test]
    fn list_plugin_parameters_reports_configured_slots_in_visual_order() {
        let doc = vst3_set();
        let result = list_plugin_parameters(&doc, &track(), 0, false, None)
            .ok()
            .unwrap();
        let ids: Vec<i64> = result["configured"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, vec![7, 45]);
        assert_eq!(result["configured"][1]["target"], "device.0.param.45");
        assert_eq!(result["free_slots"], json!({ "float": 1, "enum": 0 }));
        assert_eq!(result["available"], Value::Null);
    }

    #[test]
    fn configure_rejects_bad_devices_and_slots_before_scanning() {
        let mut doc = from_xml(
            r#"<Ableton><LiveSet><Tracks><MidiTrack Id="10"><Name><EffectiveName Value="Synth"/><UserName Value=""/></Name><DeviceChain><DeviceChain><Devices><Eq8 Id="0"/></Devices></DeviceChain></DeviceChain></MidiTrack></Tracks></LiveSet></Ableton>"#,
        );
        let selectors = vec!["0".to_string()];
        let (code, message) = failure(configure_plugin_parameters(
            &mut doc,
            &track(),
            0,
            &selectors,
            None,
        ));
        assert_eq!(code, "INVALID_ARGUMENT");
        assert_eq!(message, "device 0 is a Eq8, not a plug-in");
        assert_eq!(
            failure(configure_plugin_parameters(
                &mut doc,
                &track(),
                3,
                &selectors,
                None
            ))
            .1,
            "device index out of range: 3"
        );

        let bad =
            slot(FLOAT_SLOT, 0, 0).replace(r#"ParameterId Value="0""#, r#"ParameterId Value="x""#);
        let mut doc = plugin_set("PluginDevice", VST3_INFO, &bad);
        let (code, message) = failure(configure_plugin_parameters(
            &mut doc,
            &track(),
            0,
            &selectors,
            None,
        ));
        assert_eq!(code, "SET_SCHEMA_UNSUPPORTED");
        assert!(message.ends_with("PluginFloatParameter/ParameterId is not a number: 'x'"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn configure_reports_a_vst3_missing_from_the_database_without_writing() {
        let dir = temp_dir("configure");
        let db = crate::liveset::plugins_db::test_db(&dir, "Live-plugins-1.db", "");
        let mut doc = vst3_set();
        let before = doc.root.to_xml_string();
        let (code, message) = failure(configure_plugin_parameters(
            &mut doc,
            &track(),
            0,
            &["0".to_string()],
            Some(&db),
        ));
        assert_eq!(code, "PLUGIN_LOAD_FAILED");
        assert_eq!(
            message,
            "VST3 plug-in 'Serum' is not in Live's plug-in database"
        );
        assert_eq!(doc.root.to_xml_string(), before);
    }

    #[test]
    fn load_plugin_preset_writes_vst3_states_and_name() {
        let dir = temp_dir("vst3");
        let mut doc = vst3_set();
        let device = plugin_device(owner(&doc), 0).ok().unwrap();
        let class_id = plugin_identity(&doc, device)
            .ok()
            .unwrap()
            .class_id
            .unwrap();
        let hexed: String = class_id.iter().map(|b| format!("{b:02x}")).collect();
        let preset = dir.join("Bright Lead.vstpreset");
        std::fs::write(&preset, vstpreset_bytes(&hexed, b"COMP", Some(&b"ct"[..]))).unwrap();

        let result = load_plugin_preset(&mut doc, &track(), 0, &preset.to_string_lossy(), None)
            .ok()
            .unwrap();

        assert_eq!(result["updated_parameters"], 0);
        let state = doc.root.find(".//Vst3Preset").unwrap();
        assert_eq!(
            state.child("ProcessorState").unwrap().text.as_deref(),
            Some("\n\t\t\t\t\t\t434F4D50\n\t\t\t\t\t")
        );
        assert_eq!(
            state.child("ControllerState").unwrap().text.as_deref(),
            Some("\n6374")
        );
        assert_eq!(
            state.child("Name").unwrap().get("Value"),
            Some("Bright Lead")
        );
    }

    #[test]
    fn load_plugin_preset_rejects_bad_presets_without_writing() {
        let dir = temp_dir("vst3-bad");
        let other = dir.join("other.vstpreset");
        std::fs::write(&other, vstpreset_bytes(&"0".repeat(32), b"COMP", None)).unwrap();
        let missing = dir.join("missing.vstpreset");
        let mut doc = vst3_set();
        let before = doc.root.to_xml_string();
        assert_eq!(
            failure(load_plugin_preset(
                &mut doc,
                &track(),
                0,
                &other.to_string_lossy(),
                None
            ))
            .1,
            "the preset belongs to another VST3 plug-in"
        );
        assert_eq!(
            failure(load_plugin_preset(
                &mut doc,
                &track(),
                0,
                &missing.to_string_lossy(),
                None
            ))
            .1,
            format!("Preset file not found: {}", missing.to_string_lossy())
        );
        assert_eq!(doc.root.to_xml_string(), before);

        let device = plugin_device(owner(&doc), 0).ok().unwrap();
        let class_id = plugin_identity(&doc, device)
            .ok()
            .unwrap()
            .class_id
            .unwrap();
        let hexed: String = class_id.iter().map(|b| format!("{b:02x}")).collect();
        let good = dir.join("good.vstpreset");
        std::fs::write(&good, vstpreset_bytes(&hexed, b"COMP", None)).unwrap();
        let mut doc = plugin_set(
            "PluginDevice",
            &VST3_INFO.replace("<ControllerState />", ""),
            "",
        );
        let before = doc.root.to_xml_string();
        let (code, message) = failure(load_plugin_preset(
            &mut doc,
            &track(),
            0,
            &good.to_string_lossy(),
            None,
        ));
        assert_eq!(code, "SET_SCHEMA_UNSUPPORTED");
        assert!(message.ends_with("missing element Vst3Preset/ControllerState"));
        assert_eq!(doc.root.to_xml_string(), before);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vst2_modules_outside_plugin_folders_and_the_database_are_refused() {
        let dir = temp_dir("vst2");
        let bundle = dir.join("Evil.vst");
        std::fs::create_dir_all(&bundle).unwrap();
        let module = bundle.to_string_lossy().into_owned();
        let resolved = std::fs::canonicalize(&bundle).unwrap();
        let empty = crate::liveset::plugins_db::test_db(&dir, "empty.db", "");
        let known = crate::liveset::plugins_db::test_db(
            &dir,
            "known.db",
            &format!(
                "INSERT INTO plugin_modules VALUES (1, '{}');",
                resolved.to_string_lossy()
            ),
        );

        let (code, message) = failure(require_loadable_vst2(&module, Some(&empty)));
        assert_eq!(code, "PLUGIN_LOAD_FAILED");
        assert!(message.starts_with("Refusing to load "));
        assert!(require_loadable_vst2(&module, Some(&known)).is_ok());
        let missing = dir.join("Missing.vst").to_string_lossy().into_owned();
        assert_eq!(
            failure(require_loadable_vst2(&missing, Some(&known))).1,
            format!("VST2 plug-in not found: {missing}")
        );
        let plain = dir.join("Evil.dylib");
        std::fs::write(&plain, b"").unwrap();
        let plain_known = crate::liveset::plugins_db::test_db(
            &dir,
            "plain.db",
            &format!(
                "INSERT INTO plugin_modules VALUES (1, '{}');",
                std::fs::canonicalize(&plain).unwrap().to_string_lossy()
            ),
        );
        assert_eq!(
            failure(require_loadable_vst2(
                &plain.to_string_lossy(),
                Some(&plain_known)
            ))
            .0,
            "PLUGIN_LOAD_FAILED"
        );

        let mut doc = plugin_set("PluginDevice", &vst2_info(&module, b"FxBk", "2"), "");
        let mut fxp = b"CcnK".to_vec();
        fxp.extend(0i32.to_be_bytes());
        fxp.extend(b"FxCk");
        fxp.extend([0, 0, 0, 1, 0, 0, 0, 42, 0, 0, 0, 1, 0, 0, 0, 0]);
        fxp.extend([0u8; 32]);
        let preset = dir.join("p.fxp");
        std::fs::write(&preset, fxp).unwrap();
        let before = doc.root.to_xml_string();
        assert_eq!(
            failure(load_plugin_preset(
                &mut doc,
                &track(),
                0,
                &preset.to_string_lossy(),
                Some(&empty)
            ))
            .0,
            "PLUGIN_LOAD_FAILED"
        );
        assert_eq!(doc.root.to_xml_string(), before);
    }

    #[test]
    fn au_preset_mismatch_matches_the_python_tuple_message() {
        assert_eq!(py_optional_int(None), "None");
        let identity = PluginIdentity {
            component: Some((1, 2, 3)),
            ..PluginIdentity::new("au", "Dyn")
        };
        if cfg!(target_os = "macos") {
            let plist = br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>type</key><integer>1</integer><key>subtype</key><integer>2</integer><key>manufacturer</key><integer>4</integer></dict></plist>"#;
            assert_eq!(
                failure(au_preset_matches(&identity, plist)).1,
                "the preset belongs to another Audio Unit ((1, 2, 4))"
            );
        }
        // CoreFoundation parses OpenStep text, which plistlib rejects.
        assert_eq!(
            failure(au_preset_matches(&identity, b"{type = 1;}")).1,
            "not an Audio Unit preset: the file is not a property list"
        );
    }
}
