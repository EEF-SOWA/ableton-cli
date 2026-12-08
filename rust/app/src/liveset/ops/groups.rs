//! Create a `GroupTrack` and assign regular tracks to it (`liveset/ops/groups.py`).

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::ids::global_id_elements;
use super::super::model::{parse_int, require, require_mut_by_path, require_value, track_name};
use super::super::xml::XmlNode;
use super::automation::is_regular_track_tag;

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

fn allocate_start_id(document: &LiveSetDocument) -> Result<i64, Stop> {
    let mut max_used: Option<i64> = None;
    for el in global_id_elements(&document.root) {
        let id = parse_int(
            document,
            el.get("Id").unwrap_or(""),
            &format!("{}@Id", el.tag),
        )?;
        max_used = Some(max_used.map_or(id, |m| m.max(id)));
    }
    let current_next_raw = require_value(document, document.live_set(), "NextPointeeId", "")?;
    let current_next = parse_int(document, current_next_raw, "NextPointeeId")?;
    Ok(current_next.max(max_used.map_or(0, |m| m + 1)))
}

fn add_param(
    parent: &mut XmlNode,
    tag: &str,
    value: &str,
    next_id: &mut i64,
    min_bound: &str,
    max_bound: &str,
    mod_tag: &str,
) {
    let param = parent.sub_element(tag);
    param.sub_element("Manual").set("Value", value);
    let rng = param.sub_element("MidiControllerRange");
    rng.sub_element("Min").set("Value", min_bound);
    rng.sub_element("Max").set("Value", max_bound);
    param
        .sub_element("AutomationTarget")
        .set("Id", next_id.to_string());
    *next_id += 1;
    param.sub_element(mod_tag).set("Id", next_id.to_string());
    *next_id += 1;
}

fn build_group_track(
    track_id: i64,
    name: &str,
    color: i64,
    send_count: usize,
    next_id: &mut i64,
) -> XmlNode {
    let mut group = XmlNode::new("GroupTrack");
    group.set("Id", track_id.to_string());

    let name_el = group.sub_element("Name");
    name_el.sub_element("EffectiveName").set("Value", name);
    name_el.sub_element("UserName").set("Value", name);

    group.sub_element("Color").set("Value", color.to_string());
    group
        .sub_element("AutomationEnvelopes")
        .sub_element("Envelopes");
    group.sub_element("TrackGroupId").set("Value", "-1");

    let chain = group.sub_element("DeviceChain");
    let mixer = chain.sub_element("Mixer");
    let sends = mixer.sub_element("Sends");
    for idx in 0..send_count {
        let holder = sends.sub_element("TrackSendHolder");
        holder.set("Id", idx.to_string());
        add_param(
            holder,
            "Send",
            "0.0003162277571",
            next_id,
            "0.0003162277571",
            "1",
            "ModulationTarget",
        );
    }
    add_param(mixer, "Pan", "0", next_id, "-1", "1", "ModulationTarget");
    add_param(
        mixer,
        "Volume",
        "1",
        next_id,
        "0.0003162277571",
        "1.99526238",
        "VolumeModulationTarget",
    );
    chain.sub_element("DeviceChain").sub_element("Devices");
    group
}

pub fn create_group(
    document: &mut LiveSetDocument,
    track_indices: &[i64],
    name: &str,
    color: i64,
) -> Result<Map<String, Value>, Stop> {
    let cleaned_name = pystr::strip(name);
    if cleaned_name.is_empty() {
        return Err(invalid(
            "group name must not be empty",
            "Pass a non-empty --name.",
        ));
    }
    if track_indices.is_empty() {
        return Err(invalid(
            "at least one --track-index is required",
            "Pass --track-index.",
        ));
    }
    let mut seen = HashSet::new();
    let mut unique_indices = Vec::new();
    for &idx in track_indices {
        if seen.insert(idx) {
            unique_indices.push(idx);
        }
    }

    let (regular_positions, group_id, send_count, mut next_id, members, insert_pos) = {
        let tracks_el = require(document, document.live_set(), "Tracks", "")?;
        let regular: Vec<(usize, &XmlNode)> = tracks_el
            .children
            .iter()
            .enumerate()
            .filter(|(_, tr)| is_regular_track_tag(&tr.tag))
            .collect();

        for &idx in &unique_indices {
            let pos = usize::try_from(idx).ok().filter(|&i| i < regular.len());
            let Some(i) = pos else {
                let max_hint = regular.len() as isize - 1;
                return Err(invalid(
                    format!("track index out of range: {idx}"),
                    &format!("Use indices in 0..{max_hint}."),
                ));
            };
            let tr = regular[i].1;
            let gid = parse_int(
                document,
                require_value(document, tr, "TrackGroupId", &tr.tag)?,
                &format!("{}/TrackGroupId", tr.tag),
            )?;
            if gid >= 0 {
                return Err(invalid(
                    format!("track {idx} is already inside group {gid}"),
                    "Select ungrouped tracks.",
                ));
            }
        }

        let mut max_track_id: Option<i64> = None;
        for tr in &tracks_el.children {
            let tid = parse_int(
                document,
                tr.get("Id").unwrap_or("0"),
                &format!("{}@Id", tr.tag),
            )?;
            max_track_id = Some(max_track_id.map_or(tid, |m| m.max(tid)));
        }
        let group_id = max_track_id.unwrap_or(0) + 1;
        let send_count = tracks_el
            .children
            .iter()
            .filter(|tr| tr.tag == "ReturnTrack")
            .count();
        let next_id = allocate_start_id(document)?;

        let mut members = Vec::with_capacity(unique_indices.len());
        let mut selected_positions = Vec::with_capacity(unique_indices.len());
        let mut min_regular_idx = usize::MAX;
        for &idx in &unique_indices {
            let i = idx as usize;
            min_regular_idx = min_regular_idx.min(i);
            let (child_pos, tr) = regular[i];
            members.push(track_name(document, tr)?);
            selected_positions.push(child_pos);
        }
        let insert_pos = regular[min_regular_idx].0;
        (
            selected_positions,
            group_id,
            send_count,
            next_id,
            members,
            insert_pos,
        )
    };

    let group_el = build_group_track(group_id, cleaned_name, color, send_count, &mut next_id);

    let group_id_str = group_id.to_string();
    let doc_path = document.path_str.clone();
    let tracks_mut = require_mut_by_path(&doc_path, document.live_set_mut(), "Tracks", "")?;
    for pos in regular_positions {
        let tr = &mut tracks_mut.children[pos];
        let tag = tr.tag.clone();
        if let Some(tgid) = tr.child_mut("TrackGroupId") {
            tgid.set("Value", &group_id_str);
        } else {
            return Err(super::super::model::schema_unsupported_path(
                &doc_path,
                &format!("{tag}/TrackGroupId"),
                &format!("missing element {tag}/TrackGroupId"),
            ));
        }
    }
    tracks_mut.children.insert(insert_pos, group_el);

    let next_pointee =
        require_mut_by_path(&doc_path, document.live_set_mut(), "NextPointeeId", "")?;
    next_pointee.set("Value", next_id.to_string());

    Ok(output::object(json!({
        "group_id": group_id,
        "name": cleaned_name,
        "member_tracks": members,
    })))
}
