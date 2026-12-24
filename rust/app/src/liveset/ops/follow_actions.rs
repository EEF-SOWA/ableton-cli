//! Clip follow-action editing and shared clip lookup (`liveset/ops/follow_actions.py`).

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::model::{format_xml_number, parse_float, require, require_mut_by_path};
use super::super::xml::XmlNode;
use super::automation::{AutomationScope, resolve_owner};

const SEQUENCER: &str = "DeviceChain/MainSequencer";
const ARRANGEMENT_LANES: [&str; 2] = ["ClipTimeable", "Sample"];
const START_TOLERANCE: f64 = 1e-6;

#[derive(Clone, Copy, Debug)]
pub enum ClipLocation {
    Session {
        slot_index: usize,
    },
    Arrangement {
        lane: &'static str,
        event_index: usize,
    },
}

impl ClipLocation {
    pub fn get<'a>(&self, owner: &'a XmlNode) -> &'a XmlNode {
        match *self {
            ClipLocation::Session { slot_index } => owner
                .findall(&format!("{SEQUENCER}/ClipSlotList/ClipSlot"))[slot_index]
                .find("ClipSlot/Value/*")
                .unwrap(),
            ClipLocation::Arrangement { lane, event_index } => {
                &owner
                    .find(&format!("{SEQUENCER}/{lane}/ArrangerAutomation/Events"))
                    .unwrap()
                    .children[event_index]
            }
        }
    }

    pub fn get_mut<'a>(&self, owner: &'a mut XmlNode) -> &'a mut XmlNode {
        match *self {
            ClipLocation::Session { slot_index } => owner
                .find_mut(&format!("{SEQUENCER}/ClipSlotList"))
                .unwrap()
                .children
                .iter_mut()
                .filter(|child| child.tag == "ClipSlot")
                .nth(slot_index)
                .unwrap()
                .find_mut("ClipSlot/Value/*")
                .unwrap(),
            ClipLocation::Arrangement { lane, event_index } => {
                &mut owner
                    .find_mut(&format!("{SEQUENCER}/{lane}/ArrangerAutomation/Events"))
                    .unwrap()
                    .children[event_index]
            }
        }
    }
}

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

pub fn locate_clip(
    document: &LiveSetDocument,
    owner: &XmlNode,
    scene: Option<i64>,
    start: Option<f64>,
) -> Result<ClipLocation, Stop> {
    if let Some(scene_idx) = scene {
        let slots = owner.findall(&format!("{SEQUENCER}/ClipSlotList/ClipSlot"));
        let idx = usize::try_from(scene_idx).ok().filter(|&i| i < slots.len());
        let Some(slot_index) = idx else {
            let max_hint = slots.len() as isize - 1;
            return Err(invalid(
                format!("scene index out of range: {scene_idx}"),
                &format!("Use a scene index from 'set inspect' (0..{max_hint})."),
            ));
        };
        let candidates = slots[slot_index].findall("ClipSlot/Value/*");
        if candidates.len() != 1 {
            return Err(invalid(
                format!(
                    "expected one clip at the selected position, found {}",
                    candidates.len()
                ),
                "Pick a scene or arrangement start that holds exactly one clip; see 'set inspect'.",
            ));
        }
        return Ok(ClipLocation::Session { slot_index });
    }

    let start_val = start.ok_or(Stop::Fallback)?;
    let mut found: Vec<ClipLocation> = Vec::new();
    for lane in ARRANGEMENT_LANES {
        let path = format!("{SEQUENCER}/{lane}/ArrangerAutomation/Events");
        let Some(events_el) = owner.find(&path) else {
            continue;
        };
        for (event_index, clip) in events_el.children.iter().enumerate() {
            if !matches!(clip.tag.as_str(), "MidiClip" | "AudioClip") {
                continue;
            }
            let time = parse_float(
                document,
                clip.get("Time").unwrap_or(""),
                &format!("{}@Time", clip.tag),
            )?;
            if (time - start_val).abs() < START_TOLERANCE {
                found.push(ClipLocation::Arrangement { lane, event_index });
            }
        }
    }
    if found.len() != 1 {
        return Err(invalid(
            format!(
                "expected one clip at the selected position, found {}",
                found.len()
            ),
            "Pick a scene or arrangement start that holds exactly one clip; see 'set inspect'.",
        ));
    }
    Ok(found[0])
}

fn action_value(name: Option<&str>) -> Result<Option<String>, Stop> {
    let Some(name) = name else {
        return Ok(None);
    };
    let code = match name {
        "none" => "0",
        "stop" => "1",
        "play-again" => "2",
        "previous" => "3",
        "next" => "4",
        "first" => "5",
        "last" => "6",
        "any" => "7",
        "other" => "8",
        _ => {
            let shown = pystr::repr_str(name);
            return Err(invalid(
                format!("unknown follow action {shown}"),
                "Use one of: none, stop, play-again, previous, next, first, last, any, other.",
            ));
        }
    };
    Ok(Some(code.to_string()))
}

fn chance_value(name: &str, value: Option<f64>) -> Result<Option<String>, Stop> {
    let Some(v) = value else {
        return Ok(None);
    };
    if !v.is_finite() || !(0.0..=100.0).contains(&v) {
        return Err(invalid(
            format!(
                "{name} must be between 0 and 100, got {}",
                pystr::format_py_float(v)
            ),
            "Pass a percent.",
        ));
    }
    Ok(Some(format_xml_number(v)?))
}

fn time_value(value: Option<f64>) -> Result<Option<String>, Stop> {
    let Some(v) = value else {
        return Ok(None);
    };
    if !v.is_finite() || v < 0.0 {
        return Err(invalid(
            format!(
                "follow time must be >= 0, got {}",
                pystr::format_py_float(v)
            ),
            "Pass a length in beats.",
        ));
    }
    Ok(Some(format_xml_number(v)?))
}

fn flag_value(value: Option<bool>) -> Option<String> {
    value.map(|b| if b { "true" } else { "false" }.to_string())
}

#[allow(clippy::too_many_arguments)]
pub fn write_follow_action(
    document: &mut LiveSetDocument,
    scope: &AutomationScope,
    scene: Option<i64>,
    start: Option<f64>,
    action_a: Option<&str>,
    action_b: Option<&str>,
    chance_a: Option<f64>,
    chance_b: Option<f64>,
    time: Option<f64>,
    linked: Option<bool>,
    enabled: Option<bool>,
) -> Result<Map<String, Value>, Stop> {
    let fields: [(&str, Option<String>); 7] = [
        ("FollowActionA", action_value(action_a)?),
        ("FollowActionB", action_value(action_b)?),
        ("FollowChanceA", chance_value("chance_a", chance_a)?),
        ("FollowChanceB", chance_value("chance_b", chance_b)?),
        ("FollowTime", time_value(time)?),
        ("IsLinked", flag_value(linked)),
        ("FollowActionEnabled", flag_value(enabled)),
    ];
    let updated: Vec<&str> = fields
        .iter()
        .filter_map(|(tag, val)| val.as_ref().map(|_| *tag))
        .collect();
    if updated.is_empty() {
        return Err(invalid(
            "no follow-action option given",
            "Pass at least one follow-action option, such as --action-a or --chance-a.",
        ));
    }

    let (owner_ref, scope_payload) = resolve_owner(document, scope)?;
    let (clip_loc, clip_tag) = {
        let owner = owner_ref.get(document);
        let loc = locate_clip(document, owner, scene, start)?;
        let clip = loc.get(owner);
        let block = require(document, clip, "FollowAction", &clip.tag)?;
        for tag in &updated {
            require(document, block, tag, "FollowAction")?;
        }
        (loc, clip.tag.clone())
    };

    let doc_path = document.path_str.clone();
    let mut owner_clone = owner_ref.get(document).clone();
    let clip_mut = clip_loc.get_mut(&mut owner_clone);
    let block_mut = require_mut_by_path(&doc_path, clip_mut, "FollowAction", &clip_tag)?;
    for (tag, val) in &fields {
        if let Some(v) = val {
            require_mut_by_path(&doc_path, block_mut, tag, "FollowAction")?.set("Value", v);
        }
    }
    *owner_ref.get_mut(document) = owner_clone;

    Ok(output::object(json!({
        "scope": scope_payload,
        "scene": scene,
        "start": start,
        "clip": clip_tag,
        "updated": updated,
    })))
}

#[cfg(test)]
mod tests {
    use super::super::super::xml::parse_xml;
    use super::*;

    #[test]
    fn session_slots_are_counted_by_clip_slot_only() {
        let slot = |name: &str| {
            format!(
                "<ClipSlot><ClipSlot><Value><MidiClip Name=\"{name}\"/></Value></ClipSlot></ClipSlot>"
            )
        };
        let xml = format!(
            "<MidiTrack><DeviceChain><MainSequencer><ClipSlotList><Other/>{}<Other/>{}</ClipSlotList></MainSequencer></DeviceChain></MidiTrack>",
            slot("a"),
            slot("b")
        );
        let mut owner = parse_xml(xml.as_bytes()).ok().unwrap();
        for (slot_index, name) in [(0, "a"), (1, "b")] {
            let location = ClipLocation::Session { slot_index };
            assert_eq!(location.get(&owner).get("Name"), Some(name));
            assert_eq!(location.get_mut(&mut owner).get("Name"), Some(name));
        }
    }
}
