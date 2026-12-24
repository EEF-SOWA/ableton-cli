//! Create a `GroupTrack` and assign regular tracks to it (`liveset/ops/groups.py`).

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::ids::{global_id_elements, is_global_id_tag};
use super::super::model::{parse_int, require, require_mut_by_path, require_value, track_name};
use super::super::xml::{XmlNode, parse_xml, require_xml_text};
use super::automation::is_regular_track_tag;

const GROUP_TRACK_TEMPLATE: &str =
    include_str!("../../../../../src/ableton_cli/liveset/ops/group_track_template.xml");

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

fn resize_indexed_children(parent: &mut XmlNode, count: usize) {
    let Some(template) = parent.children.first().cloned() else {
        return;
    };
    parent.children.clear();
    for idx in 0..count {
        let mut item = template.clone();
        item.set("Id", idx.to_string());
        parent.children.push(item);
    }
}

fn reassign_global_ids(node: &mut XmlNode, next_id: &mut i64) {
    if is_global_id_tag(&node.tag) {
        node.set("Id", next_id.to_string());
        *next_id += 1;
    }
    for child in &mut node.children {
        reassign_global_ids(child, next_id);
    }
}

fn build_group_track(
    track_id: i64,
    name: &str,
    color: i64,
    send_count: usize,
    scene_count: usize,
    next_id: &mut i64,
) -> XmlNode {
    // INFALLIBLE: `group_track_template.xml` is a checked-in static asset.
    let mut group = parse_xml(GROUP_TRACK_TEMPLATE.as_bytes()).unwrap();
    group.set("Id", track_id.to_string());

    if let Some(name_el) = group.child_mut("Name") {
        for tag in ["EffectiveName", "UserName"] {
            if let Some(el) = name_el.child_mut(tag) {
                el.set("Value", name);
            }
        }
    }
    if let Some(color_el) = group.child_mut("Color") {
        color_el.set("Value", color.to_string());
    }
    if let Some(tgid_el) = group.child_mut("TrackGroupId") {
        tgid_el.set("Value", "-1");
    }

    let slot_count = scene_count.max(1);
    if let Some(slots) = group.child_mut("Slots") {
        resize_indexed_children(slots, slot_count);
    }
    if let Some(chain) = group.child_mut("DeviceChain") {
        if let Some(sends) = chain
            .child_mut("Mixer")
            .and_then(|mixer| mixer.child_mut("Sends"))
        {
            resize_indexed_children(sends, send_count);
        }
        if let Some(clip_slots) = chain
            .child_mut("FreezeSequencer")
            .and_then(|fs| fs.child_mut("ClipSlotList"))
        {
            resize_indexed_children(clip_slots, slot_count);
        }
    }

    reassign_global_ids(&mut group, next_id);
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
    require_xml_text("group name", cleaned_name)?;
    if track_indices.is_empty() {
        return Err(invalid(
            "at least one --track-index is required",
            "Pass --track-index.",
        ));
    }
    let mut unique_indices = track_indices.to_vec();
    unique_indices.sort_unstable();
    unique_indices.dedup();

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
        if unique_indices.windows(2).any(|pair| pair[1] != pair[0] + 1) {
            return Err(invalid(
                format!("tracks to group must be next to each other, got {unique_indices:?}"),
                "Live groups only adjacent tracks. Pass consecutive --track-index values.",
            ));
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

    let scene_count = document
        .live_set()
        .child("Scenes")
        .map(|s| s.children.iter().filter(|c| c.tag == "Scene").count())
        .unwrap_or(0);
    let group_el = build_group_track(
        group_id,
        cleaned_name,
        color,
        send_count,
        scene_count,
        &mut next_id,
    );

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
        if let Some(aor) = tr
            .child_mut("DeviceChain")
            .and_then(|dc| dc.child_mut("AudioOutputRouting"))
        {
            for (el_tag, val) in [
                ("Target", "AudioOut/GroupTrack"),
                ("UpperDisplayString", "Group"),
                ("LowerDisplayString", ""),
            ] {
                if let Some(el) = aor.child_mut(el_tag) {
                    el.set("Value", val);
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liveset::document::load_live_set;
    use crate::liveset::lint::lint_live_set;
    use crate::liveset::media::PROJECT_INFO_DIR;
    use std::path::Path;

    #[test]
    fn group_track_template_builds_valid_live12_group_and_passes_lint() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("rust/fixtures/Song.als");
        // Lint needs a Live project folder above the set, and git does not keep the empty marker.
        let project =
            std::env::temp_dir().join(format!("ableton-cli-group-{}", std::process::id()));
        std::fs::create_dir_all(project.join(PROJECT_INFO_DIR)).unwrap();
        std::fs::create_dir_all(project.join("Samples")).unwrap();
        for file in ["Song.als", "Samples/Clip0.wav"] {
            std::fs::copy(fixture.with_file_name(file), project.join(file)).unwrap();
        }
        let set_path = project.join("Song.als");
        let mut doc = load_live_set(&set_path.to_string_lossy()).ok().unwrap();
        let res = create_group(&mut doc, &[0, 1], "E2E-Group", 0)
            .ok()
            .unwrap();
        assert_eq!(res["name"], "E2E-Group");

        let lint = lint_live_set(&doc);
        std::fs::remove_dir_all(&project).unwrap();
        assert_eq!(lint["error_count"], 0);
        assert_eq!(lint["warning_count"], 0);

        let gt = doc
            .live_set()
            .child("Tracks")
            .unwrap()
            .children
            .iter()
            .find(|c| c.tag == "GroupTrack")
            .expect("GroupTrack inserted");
        assert!(gt.find("DeviceChain/AudioOutputRouting").is_some());
        assert!(gt.find("DeviceChain/FreezeSequencer").is_some());
        assert!(gt.find("DeviceChain/Mixer/Speaker").is_some());
        assert!(gt.find("TrackDelay").is_some());

        // Member tracks with AudioOutputRouting are routed to AudioOut/GroupTrack.
        for tr in &doc.live_set().child("Tracks").unwrap().children {
            if tr.tag != "GroupTrack"
                && tr.child("TrackGroupId").and_then(|e| e.get("Value"))
                    == Some(&res["group_id"].as_i64().unwrap().to_string())
                && let Some(aor) = tr.find("DeviceChain/AudioOutputRouting")
            {
                assert_eq!(
                    aor.child("Target").and_then(|e| e.get("Value")),
                    Some("AudioOut/GroupTrack")
                );
            }
        }
    }

    #[test]
    fn create_group_needs_adjacent_tracks_in_any_order() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/Song.als");
        let load = || {
            let mut doc = load_live_set(&fixture.to_string_lossy()).ok().unwrap();
            let tracks = doc.live_set_mut().child_mut("Tracks").unwrap();
            let first = tracks
                .children
                .iter()
                .position(|tr| is_regular_track_tag(&tr.tag))
                .unwrap();
            let extra = tracks.children[first].clone();
            tracks.children.insert(first, extra);
            doc
        };
        assert!(matches!(
            create_group(&mut load(), &[2, 0], "Drums", 0),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT"
                && e.message == "tracks to group must be next to each other, got [0, 2]"
        ));
        assert!(create_group(&mut load(), &[2, 1, 0, 1], "Drums", 0).is_ok());
    }
}
