//! Map Live's built-in Max for Live LFO to a parameter in a Live Set file, as in
//! `src/ableton_cli/liveset/ops/modulators.py`.
//!
//! The LFO stores each map slot as four `MxDIdRef` entries in its `IdRefList`. They name objects
//! inside the device patch and point at the target parameter through the `LomId` that Live gives
//! the parameter element. Writing both restores the mapping when Live opens the set.

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::model::require;
use super::super::xml::XmlNode;
use super::automation::{AutomationScope, resolve_owner, resolve_parameter};

pub const LFO_PATCH: &str = "Devices/Audio Effects/LFO/Ableton Folder Info/LFO.amxd";
/// Patch object prefixes of LFO map slots 1-8, recorded from sets saved by Live 12.4.
const LFO_SLOT_PREFIXES: [&str; 8] = [
    "obj-7.1",
    "obj-23::obj-1.1",
    "obj-23::obj-3.1",
    "obj-23::obj-4.1",
    "obj-23::obj-5.1",
    "obj-23::obj-6.1",
    "obj-23::obj-8.1",
    "obj-23::obj-9.1",
];
/// (object suffix, property, points at the target) for the four entries of one slot.
const SLOT_REFS: [(&str, &str, bool); 4] = [
    ("::obj-16::obj-5", "id", true),
    ("::obj-16::obj-130", "", true),
    ("::obj-10", "", true),
    ("::obj-5", "", false),
];

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

fn lfo_device(owner: &XmlNode, device_index: i64) -> Result<&XmlNode, Stop> {
    let devices = owner.findall("DeviceChain/DeviceChain/Devices/*");
    let device = usize::try_from(device_index)
        .ok()
        .and_then(|i| devices.get(i).copied())
        .ok_or_else(|| {
            invalid(
                format!("device index out of range: {device_index}"),
                "Use a top-level device index from 'set inspect'.",
            )
        })?;
    let patch = device
        .find("PatchSlot/Value/MxPatchRef/FileRef/RelativePath")
        .and_then(|el| el.get("Value"));
    if patch != Some(LFO_PATCH) {
        return Err(invalid(
            format!("device {device_index} is not Live's built-in LFO"),
            "Pick the LFO (Max for Live) device index from 'set inspect'. Other modulators are not supported.",
        ));
    }
    Ok(device)
}

fn value_int(node: &XmlNode) -> Result<i64, Stop> {
    match pystr::parse_int(node.get("Value").unwrap_or("0")) {
        pystr::IntParse::Value(v) => Ok(v),
        _ => Err(Stop::Fallback),
    }
}

fn ref_name(r: &XmlNode) -> &str {
    r.child("Name").and_then(|el| el.get("Value")).unwrap_or("")
}

fn value_child(parent: &mut XmlNode, tag: &str, value: &str) {
    parent.sub_element(tag).set("Value", value);
}

pub fn map_lfo(
    doc: &mut LiveSetDocument,
    scope: &AutomationScope,
    device_index: i64,
    slot: i64,
    target_scope: &AutomationScope,
    target: &str,
) -> Result<Map<String, Value>, Stop> {
    if !(1..=LFO_SLOT_PREFIXES.len() as i64).contains(&slot) {
        return Err(invalid(
            format!("LFO map slot must be 1-8, got {slot}"),
            "Pass --slot 1..8.",
        ));
    }
    let (owner_ref, scope_payload) = resolve_owner(doc, scope)?;
    let device = lfo_device(owner_ref.get(doc), device_index)?;
    let (target_ref, target_payload) = resolve_owner(doc, target_scope)?;
    let (parameter, label) = resolve_parameter(doc, target_ref.get(doc), target_scope, target)?;
    let refs = require(doc, device, "IdRefList/IdRefList", &device.tag)?;
    let lom = require(doc, parameter, "LomId", &parameter.tag)?;
    let (refs_ptr, lom_ptr) = (refs as *const XmlNode, lom as *const XmlNode);

    let current = value_int(lom)?;
    let lom_id = if current != 0 {
        current
    } else {
        let mut used = 0;
        for node in doc.root.iter_all() {
            if node.tag == "LomId" || node.tag == "LomIdView" {
                used = used.max(value_int(node)?);
            }
        }
        let new_id = used + 1;
        doc.root
            .node_mut(lom_ptr)
            .ok_or(Stop::Fallback)?
            .set("Value", new_id.to_string());
        new_id
    };

    let prefix = LFO_SLOT_PREFIXES[(slot - 1) as usize];
    let refs = doc.root.node_mut(refs_ptr).ok_or(Stop::Fallback)?;
    let before = refs.children.len();
    let stale_prefix = format!("{prefix}::");
    refs.children
        .retain(|r| !ref_name(r).starts_with(&stale_prefix));
    let replaced = refs.children.len() != before;
    for (suffix, prop, points_at_target) in SLOT_REFS {
        let r = refs.sub_element("MxDIdRef");
        value_child(r, "Name", &format!("{prefix}{suffix}"));
        value_child(
            r,
            "LomId",
            &if points_at_target { lom_id } else { 0 }.to_string(),
        );
        value_child(r, "Property", prop);
    }
    for (index, r) in refs.children.iter_mut().enumerate() {
        r.set("Id", index.to_string());
    }

    Ok(output::object(json!({
        "scope": scope_payload,
        "device_index": device_index,
        "slot": slot,
        "target_scope": target_payload,
        "target": target,
        "parameter": label,
        "replaced": replaced,
    })))
}
