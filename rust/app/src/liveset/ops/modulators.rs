//! Map Live's built-in Max for Live LFO to a parameter in a Live Set file, as in
//! `src/ableton_cli/liveset/ops/modulators.py`.
//!
//! The LFO stores each map slot as four `MxDIdRef` entries in its `IdRefList`. They name objects
//! inside the device patch and point at the target parameter through the `LomId` that Live gives
//! the parameter element. Writing both restores the mapping when Live opens the set.

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;

use super::super::document::LiveSetDocument;
use super::super::model::{parse_int, require};
use super::super::xml::XmlNode;
use super::automation::{
    AutomationScope, resolve_owner, resolve_parameter, top_level_device, top_level_device_mut,
};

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
    let device = top_level_device(owner, device_index)?;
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

/// One more than the highest `LomId` in the set, counting `<LomId>`/`<LomIdView>` values and
/// `LomId` attributes such as `<DevicesListWrapper LomId="3"/>`.
fn next_lom_id(doc: &LiveSetDocument) -> Result<i64, Stop> {
    let mut used = 0;
    for node in doc.root.iter_all() {
        if node.tag == "LomId" || node.tag == "LomIdView" {
            used = used.max(parse_int(doc, node.get("Value").unwrap_or("0"), &node.tag)?);
        }
        if let Some(attribute) = node.get("LomId") {
            used = used.max(parse_int(doc, attribute, &format!("{}@LomId", node.tag))?);
        }
    }
    Ok(used + 1)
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
    let target_owner = target_ref.get(doc);
    let (parameter, label) = resolve_parameter(doc, target_owner, target_scope, target)?;
    require(doc, device, "IdRefList/IdRefList", &device.tag)?;
    let lom = require(doc, parameter, "LomId", &parameter.tag)?;
    let where_ = format!("{}/LomId", parameter.tag);
    let current = parse_int(doc, lom.get("Value").unwrap_or("0"), &where_)?;
    let lom_id = if current != 0 {
        current
    } else {
        let new_id = next_lom_id(doc)?;
        let lom_path = target_owner.path_to(lom).ok_or(Stop::Fallback)?;
        target_ref
            .get_mut(doc)
            .at_mut(&lom_path)
            .ok_or(Stop::Fallback)?
            .set("Value", new_id.to_string());
        new_id
    };

    let prefix = LFO_SLOT_PREFIXES[(slot - 1) as usize];
    let refs = top_level_device_mut(owner_ref.get_mut(doc), device_index)
        .and_then(|device| device.find_mut("IdRefList/IdRefList"))
        .ok_or(Stop::Fallback)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liveset::document::from_xml;

    fn track(index: i64) -> AutomationScope {
        AutomationScope::Track {
            index: Some(index),
            name: None,
        }
    }

    fn lfo_set(lfo_patch: &str, pan_lom: &str) -> LiveSetDocument {
        let name =
            |n: &str| format!(r#"<Name><EffectiveName Value="{n}"/><UserName Value=""/></Name>"#);
        let slot = concat!(
            r#"<PluginFloatParameter Id="0"><ParameterName Value="Cutoff"/><ParameterId Value="45"/>"#,
            r#"<VisualIndex Value="0"/><ParameterValue><LomId Value="0"/><Manual Value="0.5"/>"#,
            r#"<MidiControllerRange><Min Value="0"/><Max Value="1"/></MidiControllerRange>"#,
            r#"<AutomationTarget Id="5000"/><ModulationTarget Id="5001"/></ParameterValue>"#,
            r#"</PluginFloatParameter>"#,
        );
        from_xml(&format!(
            concat!(
                r#"<Ableton><LiveSet><Tracks>"#,
                r#"<MidiTrack Id="10">{mod_name}<DeviceChain><DeviceChain><Devices>"#,
                r#"<MxDeviceAudioEffect Id="0"><PatchSlot><Value><MxPatchRef><FileRef>"#,
                r#"<RelativePath Value="{patch}"/></FileRef></MxPatchRef></Value></PatchSlot>"#,
                r#"<IdRefList><IdRefList/></IdRefList></MxDeviceAudioEffect>"#,
                r#"</Devices></DeviceChain></DeviceChain></MidiTrack>"#,
                r#"<AudioTrack Id="11">{target_name}<DeviceChain><Mixer>"#,
                r#"<Volume><LomId Value="0"/></Volume><Pan><LomId Value="{pan}"/></Pan></Mixer>"#,
                r#"<DeviceChain><Devices><PluginDevice Id="0"><ParameterList>{slot}</ParameterList>"#,
                r#"</PluginDevice></Devices><DevicesListWrapper LomId="20"/></DeviceChain>"#,
                r#"</DeviceChain></AudioTrack>"#,
                r#"</Tracks><LomIdView Value="7"/></LiveSet></Ableton>"#,
            ),
            mod_name = name("Mod"),
            target_name = name("Target"),
            patch = lfo_patch,
            pan = pan_lom,
            slot = slot,
        ))
    }

    fn refs(doc: &LiveSetDocument) -> Vec<(String, String, String)> {
        let value =
            |r: &XmlNode, tag: &str| r.child(tag).unwrap().get("Value").unwrap().to_string();
        doc.root
            .find(".//MxDeviceAudioEffect/IdRefList/IdRefList")
            .unwrap()
            .children
            .iter()
            .map(|r| {
                (
                    r.get("Id").unwrap().to_string(),
                    value(r, "Name"),
                    value(r, "LomId"),
                )
            })
            .collect()
    }

    fn failure<T>(result: Result<T, Stop>) -> (String, String) {
        match result {
            Err(Stop::Error(e)) => (e.code.clone(), e.message.clone()),
            _ => panic!("expected an error"),
        }
    }

    #[test]
    fn a_new_lom_id_skips_list_wrapper_ids() {
        let mut doc = lfo_set(LFO_PATCH, "5");
        let result = map_lfo(&mut doc, &track(0), 0, 2, &track(1), "mixer.volume")
            .ok()
            .unwrap();
        assert_eq!(result["parameter"], "Volume");
        assert_eq!(result["replaced"], false);
        let volume = doc
            .root
            .find(".//AudioTrack/DeviceChain/Mixer/Volume/LomId")
            .unwrap();
        assert_eq!(volume.get("Value"), Some("21"));
        let names: Vec<(String, String, String)> = refs(&doc);
        assert_eq!(
            names[0],
            (
                "0".into(),
                "obj-23::obj-1.1::obj-16::obj-5".into(),
                "21".into()
            )
        );
        assert_eq!(names[3].2, "0");
    }

    #[test]
    fn an_existing_lom_id_is_reused_and_remapping_replaces_the_slot() {
        let mut doc = lfo_set(LFO_PATCH, "5");
        map_lfo(&mut doc, &track(0), 0, 1, &track(1), "mixer.volume")
            .ok()
            .unwrap();
        let result = map_lfo(&mut doc, &track(0), 0, 1, &track(1), "mixer.pan")
            .ok()
            .unwrap();
        assert_eq!(result["replaced"], true);
        let all = refs(&doc);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].2, "5");
        assert_eq!(
            all.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
            ["0", "1", "2", "3"]
        );
    }

    #[test]
    fn a_configured_plugin_parameter_can_be_mapped() {
        let mut doc = lfo_set(LFO_PATCH, "5");
        let result = map_lfo(&mut doc, &track(0), 0, 3, &track(1), "device.0.param.45")
            .ok()
            .unwrap();
        assert_eq!(result["parameter"], "Cutoff");
        let lom = doc
            .root
            .find(".//PluginFloatParameter/ParameterValue/LomId")
            .unwrap();
        assert_eq!(lom.get("Value"), Some("21"));
        assert_eq!(refs(&doc)[0].2, "21");
    }

    #[test]
    fn bad_devices_slots_and_lom_ids_leave_the_set_untouched() {
        let mut doc = lfo_set("Devices/Other.amxd", "5");
        let before = doc.root.to_xml_string();
        assert_eq!(
            failure(map_lfo(
                &mut doc,
                &track(0),
                0,
                1,
                &track(1),
                "mixer.volume"
            ))
            .1,
            "device 0 is not Live's built-in LFO"
        );
        assert_eq!(
            failure(map_lfo(
                &mut doc,
                &track(0),
                0,
                9,
                &track(1),
                "mixer.volume"
            ))
            .1,
            "LFO map slot must be 1-8, got 9"
        );
        assert_eq!(doc.root.to_xml_string(), before);

        let mut doc = lfo_set(LFO_PATCH, "x");
        let before = doc.root.to_xml_string();
        let (code, message) = failure(map_lfo(&mut doc, &track(0), 0, 1, &track(1), "mixer.pan"));
        assert_eq!(code, "SET_SCHEMA_UNSUPPORTED");
        assert!(
            message.ends_with("Pan/LomId is not a number: 'x'"),
            "{message}"
        );
        assert_eq!(doc.root.to_xml_string(), before);
    }
}
