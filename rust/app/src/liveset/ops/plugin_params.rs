//! Read and fill the parameter slots that Live's Configure uses for a plug-in device, as in
//! `src/ableton_cli/liveset/ops/plugin_params.py`.
//!
//! A plug-in device keeps a fixed `ParameterList`: 128 `PluginFloatParameter` slots for VST2
//! and VST3, plus 128 `PluginEnumParameter` slots for Audio Units. A free slot has `ParameterId`
//! -1. Configure writes the plug-in's parameter ID, its name and the next `VisualIndex` into a
//! free slot; the slot's existing `AutomationTarget` makes it automatable.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::model::{
    format_py_g_precision, parse_int, require, require_mut_by_path, require_value,
    schema_unsupported,
};
use super::super::plugin_scan::{
    PluginParameter, Vst2Preset, au_preset_codes, hex_decode, load_failed, parse_fxp,
    parse_vstpreset, scan_au, scan_vst2, scan_vst3,
};
use super::super::plugins_db::vst3_module_path;
use super::super::xml::XmlNode;
use super::automation::{AutomationScope, resolve_owner};

pub const FLOAT_SLOT: &str = "PluginFloatParameter";
pub const ENUM_SLOT: &str = "PluginEnumParameter";
const PARAMS_HINT: &str =
    "Pass a parameter ID or exact name from 'set plugins params --available'.";
const VST2_BANK_CHUNK: i64 = i32::from_be_bytes(*b"FBCh") as i64;
const VST2_PROGRAM_CHUNK: i64 = i32::from_be_bytes(*b"FPCh") as i64;

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

pub struct PluginIdentity {
    pub format: &'static str,
    pub name: String,
    pub class_id: Option<Vec<u8>>,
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

fn top_level_device(owner: &XmlNode, device_index: i64) -> Result<&XmlNode, Stop> {
    let devices = owner.findall("DeviceChain/DeviceChain/Devices/*");
    usize::try_from(device_index)
        .ok()
        .and_then(|i| devices.get(i).copied())
        .ok_or_else(|| {
            invalid(
                format!("device index out of range: {device_index}"),
                "Use a top-level device index from 'set inspect'.",
            )
        })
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
    let count = usize::try_from(int_value(doc, preset, "ParameterCount", &where_)?)
        .map_err(|_| Stop::Fallback)?;
    let little = preset.child("ByteOrder").and_then(|el| el.get("Value")) == Some("2");
    if data.len() < 4 * count {
        return Err(schema_unsupported(
            doc,
            &format!("{where_}/Buffer"),
            "Buffer is shorter than its parameters",
        ));
    }
    let values = data[data.len() - 4 * count..]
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
            let mut class_id = Vec::with_capacity(16);
            for i in 0..4 {
                let field = int_value(doc, info, &format!("Uid/Fields.{i}"), &where_)?;
                class_id.extend(((field & 0xFFFF_FFFF) as u32).to_be_bytes());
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

pub fn scan_plugin(
    identity: &PluginIdentity,
    db: Option<&str>,
) -> Result<Vec<PluginParameter>, Stop> {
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

fn value_int(slot: &XmlNode, tag: &str) -> Result<i64, Stop> {
    let raw = slot
        .child(tag)
        .and_then(|el| el.get("Value"))
        .ok_or(Stop::Fallback)?;
    match pystr::parse_int(raw) {
        pystr::IntParse::Value(v) => Ok(v),
        _ => Err(Stop::Fallback),
    }
}

/// Indices of the Configure slots in the device's `ParameterList`.
fn slots(doc: &LiveSetDocument, device: &XmlNode) -> Result<Vec<usize>, Stop> {
    let list = require(doc, device, "ParameterList", &device.tag)?;
    let mut out = Vec::new();
    for (index, slot) in list.children.iter().enumerate() {
        if slot.tag != FLOAT_SLOT && slot.tag != ENUM_SLOT {
            continue;
        }
        for tag in ["ParameterName", "ParameterId", "VisualIndex"] {
            require_value(doc, slot, tag, &slot.tag)?;
        }
        value_int(slot, "ParameterId")?;
        value_int(slot, "VisualIndex")?;
        out.push(index);
    }
    Ok(out)
}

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

fn param_list(device: &XmlNode) -> &XmlNode {
    // INFALLIBLE: callers ran `slots`, which requires ParameterList.
    device.child("ParameterList").unwrap()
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
    let list = param_list(device);
    let configured_ids: Vec<i64> = configured(list, &indices)
        .into_iter()
        .map(|i| slot_id(&list.children[i]))
        .collect();
    let configured_payload: Vec<Value> = configured(list, &indices)
        .into_iter()
        .map(|i| slot_payload(&list.children[i], device_index))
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
    let mut matches: Vec<&PluginParameter> =
        if !selector.is_empty() && selector.bytes().all(|b| b.is_ascii_digit()) {
            let id: i64 = selector.parse().map_err(|_| Stop::Fallback)?;
            parameters.iter().filter(|p| p.id == id).collect()
        } else {
            parameters.iter().filter(|p| p.name == selector).collect()
        };
    if matches.is_empty() && !selector.bytes().all(|b| b.is_ascii_digit()) {
        let folded = selector.to_lowercase();
        matches = parameters
            .iter()
            .filter(|p| p.name.to_lowercase() == folded)
            .collect();
    }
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

/// Clone of the selected plug-in device and a pointer to the original for writing it back.
fn device_copy(
    doc: &LiveSetDocument,
    scope: &AutomationScope,
    device_index: i64,
) -> Result<(Value, *const XmlNode, XmlNode), Stop> {
    let (owner_ref, scope_payload) = resolve_owner(doc, scope)?;
    let device = plugin_device(owner_ref.get(doc), device_index)?;
    Ok((scope_payload, device as *const XmlNode, device.clone()))
}

fn write_back(
    doc: &mut LiveSetDocument,
    original: *const XmlNode,
    device: XmlNode,
) -> Result<(), Stop> {
    *doc.root.node_mut(original).ok_or(Stop::Fallback)? = device;
    Ok(())
}

pub fn configure_plugin_parameters(
    doc: &mut LiveSetDocument,
    scope: &AutomationScope,
    device_index: i64,
    selectors: &[String],
    db: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let (scope_payload, original, mut device) = device_copy(doc, scope, device_index)?;
    let identity = plugin_identity(doc, &device)?;
    let indices = slots(doc, &device)?;
    let scanned = scan_plugin(&identity, db)?;
    let mut wanted: Vec<&PluginParameter> = Vec::new();
    for selector in selectors {
        let parameter = resolve(selector, &scanned)?;
        if !wanted.contains(&parameter) {
            wanted.push(parameter);
        }
    }
    let list = device.child_mut("ParameterList").ok_or(Stop::Fallback)?;
    let configured_slots = configured(list, &indices);
    let used: Vec<i64> = configured_slots
        .iter()
        .map(|&i| slot_id(&list.children[i]))
        .collect();
    let first_visual = 1 + configured_slots
        .iter()
        .map(|&i| visual_index(&list.children[i]))
        .max()
        .unwrap_or(-1);
    let mut added = Vec::new();
    let new = wanted.iter().filter(|p| !used.contains(&p.id));
    for (next_visual, parameter) in (first_visual..).zip(new) {
        let enum_slot = identity.format == "au" && parameter.item_count.is_some();
        let kind = if enum_slot { ENUM_SLOT } else { FLOAT_SLOT };
        let Some(&slot) = free(list, &indices, kind).first() else {
            return Err(invalid(
                format!(
                    "no free {} parameter slot left for {}",
                    if enum_slot { "enum" } else { "float" },
                    pystr::repr_str(&parameter.name)
                ),
                "Live keeps at most 128 configured parameters of each kind per device.",
            ));
        };
        fill(&mut list.children[slot], parameter, next_visual);
        added.push(slot_payload(&list.children[slot], device_index));
    }
    let already: Vec<Value> = wanted
        .iter()
        .filter(|p| used.contains(&p.id))
        .map(|p| Value::Object(p.to_map()))
        .collect();
    let free_slots = free_counts(list, &indices);
    write_back(doc, original, device)?;
    Ok(output::object(json!({
        "scope": scope_payload,
        "device": device_payload(device_index, &identity),
        "added": added,
        "already_configured": already,
        "free_slots": free_slots,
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
    let codes = au_preset_codes(data)
        .map_err(|err| preset_mismatch(format!("not an Audio Unit preset: {err}")))?;
    let (t, s, m) = identity.component.ok_or(Stop::Fallback)?;
    if codes != [Some(i64::from(t)), Some(i64::from(s)), Some(i64::from(m))] {
        return Err(preset_mismatch(format!(
            "the preset belongs to another Audio Unit ({}, {}, {})",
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
) -> Result<Map<String, Value>, Stop> {
    let (scope_payload, original, mut device) = device_copy(doc, scope, device_index)?;
    let identity = plugin_identity(doc, &device)?;
    let path = Path::new(preset_path);
    if !path.is_file() {
        return Err(invalid(
            format!("Preset file not found: {preset_path}"),
            "Pass an existing preset file.",
        ));
    }
    let data = std::fs::read(path).map_err(|_| Stop::Fallback)?;
    let device_tag = device.tag.clone();
    let info = require_mut_by_path(&doc.path_str, &mut device, "PluginDesc/*", &device_tag)?;
    let info_tag = info.tag.clone();
    let mut values: Vec<PluginParameter> = Vec::new();
    let preset_tag = match identity.format {
        "vst3" => "Preset/Vst3Preset",
        "vst2" => "Preset/VstPreset",
        _ => "Preset/AuPreset",
    };
    let preset = require_mut_by_path(&doc.path_str, info, preset_tag, &info_tag)?;
    let short_tag = preset.tag.clone();
    match identity.format {
        "vst3" => {
            let parsed = parse_vstpreset(&data)?;
            if Some(&parsed.class_id) != identity.class_id.as_ref() {
                return Err(preset_mismatch(
                    "the preset belongs to another VST3 plug-in",
                ));
            }
            for tag in ["ProcessorState", "ControllerState"] {
                require_mut_by_path(&doc.path_str, preset, tag, &short_tag)?;
            }
            set_hex(
                preset.child_mut("ProcessorState").ok_or(Stop::Fallback)?,
                &parsed.component,
            );
            let controller = parsed.controller.unwrap_or_default();
            set_hex(
                preset.child_mut("ControllerState").ok_or(Stop::Fallback)?,
                &controller,
            );
        }
        "vst2" => {
            let parsed = parse_fxp(&data)?;
            if Some(parsed.unique_id) != identity.unique_id {
                return Err(preset_mismatch(
                    "the preset belongs to another VST2 plug-in",
                ));
            }
            let kind = int_value(doc, preset, "Type", &short_tag)?;
            let module = identity.module.as_deref().ok_or(Stop::Fallback)?;
            let unique_id = identity.unique_id.ok_or(Stop::Fallback)?;
            let (scanned, state) = scan_vst2(
                module,
                unique_id,
                Some(&parsed),
                Some(kind == VST2_BANK_CHUNK),
            )?;
            let buffer = require_mut_by_path(&doc.path_str, preset, "Buffer", &short_tag)?;
            set_hex(buffer, &state.ok_or(Stop::Fallback)?);
            values = scanned;
        }
        _ => {
            au_preset_matches(&identity, &data)?;
            let component = identity.component.ok_or(Stop::Fallback)?;
            let (scanned, state) = scan_au(component, Some(&data), true)?;
            let buffer = require_mut_by_path(&doc.path_str, preset, "Buffer", &short_tag)?;
            set_hex(buffer, &state.ok_or(Stop::Fallback)?);
            values = scanned;
        }
    }
    if let Some(name) = preset.child_mut("Name") {
        let stem = path
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned());
        name.set("Value", stem);
    }
    let indices = slots(doc, &device)?;
    let list = device.child_mut("ParameterList").ok_or(Stop::Fallback)?;
    let mut updated = 0;
    for index in configured(list, &indices) {
        let slot = &mut list.children[index];
        let id = slot_id(slot);
        let Some(value) = values.iter().find(|p| p.id == id).and_then(|p| p.value) else {
            continue;
        };
        let enum_slot = slot.tag == ENUM_SLOT;
        let Some(manual) = slot.find_mut("ParameterValue/Manual") else {
            continue;
        };
        manual.set("Value", manual_text(enum_slot, value));
        updated += 1;
    }
    write_back(doc, original, device)?;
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
        ];
        assert_eq!(resolve("45", &params).ok().unwrap().id, 45);
        assert_eq!(resolve("fil cutoff", &params).ok().unwrap().id, 45);
        match resolve("Dup", &params) {
            Err(Stop::Error(e)) => assert_eq!(e.message, "parameter name 'Dup' is ambiguous"),
            _ => panic!("expected ambiguity"),
        }
        assert!(resolve("77", &params).is_err());
    }
}
