//! Offline `set inspect` summary extraction, matching `liveset/inspect.py`.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;

use super::document::LiveSetDocument;
use super::model::{
    envelope_events_by_target, parse_float, parse_int, require, require_value, schema_unsupported,
    track_name,
};
use super::xml::XmlNode;

const RETURN_TRACK_TAG: &str = "ReturnTrack";
const MIXER: &str = "MainTrack/DeviceChain/Mixer";
const TIME_SIGNATURE_BASE: i64 = 99;

fn track_type(tag: &str) -> Option<&'static str> {
    match tag {
        "MidiTrack" => Some("midi"),
        "AudioTrack" => Some("audio"),
        "GroupTrack" => Some("group"),
        _ => None,
    }
}

fn parameter_effective_value<'a>(
    document: &'a LiveSetDocument,
    path: &str,
    envelopes: &HashMap<String, Vec<&'a XmlNode>>,
) -> Result<(String, bool), Stop> {
    let parameter = require(document, document.live_set(), path, "")?;
    let manual = require_value(document, parameter, "Manual", path)?;
    let target = require(document, parameter, "AutomationTarget", path)?
        .get("Id")
        .unwrap_or("");
    let events = envelopes.get(target).map(Vec::as_slice).unwrap_or(&[]);
    let mut defaults = Vec::new();
    for event in events {
        let time_raw = event.get("Time").unwrap_or("0");
        let t = parse_float(document, time_raw, &format!("{path}/Envelope/Time"))?;
        if t < 0.0 {
            defaults.push(*event);
        }
    }
    let value = defaults
        .first()
        .and_then(|e| e.get("Value"))
        .unwrap_or(manual)
        .to_string();
    let automated = events.len() > defaults.len();
    Ok((value, automated))
}

fn song_summary(document: &LiveSetDocument) -> Result<Value, Stop> {
    let envelopes = envelope_events_by_target(&document.root);
    let (tempo_raw, tempo_automated) =
        parameter_effective_value(document, &format!("{MIXER}/Tempo"), &envelopes)?;
    let (signature_raw, _) =
        parameter_effective_value(document, &format!("{MIXER}/TimeSignature"), &envelopes)?;
    let encoded = parse_int(document, &signature_raw, &format!("{MIXER}/TimeSignature"))?;
    if encoded < 0 || (encoded / TIME_SIGNATURE_BASE) > 62 {
        return Err(Stop::Fallback);
    }
    let tempo = parse_float(document, &tempo_raw, &format!("{MIXER}/Tempo"))?;
    let live_set = document.live_set();
    let root_note = parse_int(
        document,
        require_value(document, live_set, "ScaleInformation/Root", "")?,
        "ScaleInformation/Root",
    )?;
    let name_index = parse_int(
        document,
        require_value(document, live_set, "ScaleInformation/Name", "")?,
        "ScaleInformation/Name",
    )?;
    let in_key = require_value(document, live_set, "InKey", "")? == "true";

    Ok(json!({
        "tempo": tempo,
        "tempo_automated": tempo_automated,
        "time_signature": {
            "numerator": encoded % TIME_SIGNATURE_BASE + 1,
            "denominator": 1_i64 << (encoded / TIME_SIGNATURE_BASE),
        },
        "scale": {
            "root_note": root_note,
            "name_index": name_index,
            "in_key": in_key,
        },
    }))
}

fn plugin_name(info: &XmlNode) -> Option<&str> {
    for tag in ["PlugName", "Name"] {
        if let Some(el) = info.child(tag)
            && let Some(val) = el.get("Value")
            && !val.is_empty()
        {
            return Some(val);
        }
    }
    None
}

fn device_summary(device: &XmlNode) -> Value {
    let user_name = device
        .child("UserName")
        .and_then(|el| el.get("Value"))
        .filter(|v| !v.is_empty());
    let name = user_name.or_else(|| device.find("PluginDesc/*").and_then(plugin_name));
    json!({
        "class": device.tag,
        "name": name,
    })
}

fn track_base(
    document: &LiveSetDocument,
    track: &XmlNode,
) -> Result<(i64, String, i64, Vec<Value>), Stop> {
    let where_ctx = &track.tag;
    let id = parse_int(
        document,
        track.get("Id").unwrap_or(""),
        &format!("{where_ctx}@Id"),
    )?;
    let name = track_name(document, track)?;
    let color = parse_int(
        document,
        require_value(document, track, "Color", where_ctx)?,
        &format!("{where_ctx}/Color"),
    )?;
    let devices = track
        .findall("DeviceChain/DeviceChain/Devices/*")
        .into_iter()
        .map(device_summary)
        .collect();
    Ok((id, name, color, devices))
}

fn regular_track_summary(
    document: &LiveSetDocument,
    index: usize,
    track: &XmlNode,
) -> Result<Value, Stop> {
    let (id, name, color, devices) = track_base(document, track)?;
    let group_id_raw = parse_int(
        document,
        require_value(document, track, "TrackGroupId", &track.tag)?,
        &format!("{}/TrackGroupId", track.tag),
    )?;
    let group_id = if group_id_raw < 0 {
        Value::Null
    } else {
        json!(group_id_raw)
    };
    let sequencer = "DeviceChain/MainSequencer";
    let session_clip_count = track
        .findall(&format!(
            "{sequencer}/ClipSlotList/ClipSlot/ClipSlot/Value/*"
        ))
        .len();
    let arrangement_clip_count = track
        .findall(&format!(
            "{sequencer}/ClipTimeable/ArrangerAutomation/Events/*"
        ))
        .len()
        + track
            .findall(&format!("{sequencer}/Sample/ArrangerAutomation/Events/*"))
            .len();

    Ok(json!({
        "index": index,
        "id": id,
        "type": track_type(&track.tag).unwrap(),
        "name": name,
        "color": color,
        "group_id": group_id,
        "devices": devices,
        "session_clip_count": session_clip_count,
        "arrangement_clip_count": arrangement_clip_count,
    }))
}

fn tracks_summary(document: &LiveSetDocument) -> Result<(Vec<Value>, Vec<Value>), Stop> {
    let tracks_el = require(document, document.live_set(), "Tracks", "")?;
    for track in &tracks_el.children {
        if track.tag != RETURN_TRACK_TAG && track_type(&track.tag).is_none() {
            return Err(schema_unsupported(
                document,
                &track.tag,
                &format!("unknown track type {}", track.tag),
            ));
        }
    }
    let mut regular = Vec::new();
    let mut returns = Vec::new();
    for track in &tracks_el.children {
        if track_type(&track.tag).is_some() {
            let index = regular.len();
            regular.push(regular_track_summary(document, index, track)?);
        } else if track.tag == RETURN_TRACK_TAG {
            let index = returns.len();
            let (id, name, color, devices) = track_base(document, track)?;
            returns.push(json!({
                "index": index,
                "id": id,
                "name": name,
                "color": color,
                "devices": devices,
            }));
        }
    }
    Ok((regular, returns))
}

fn locators_summary(document: &LiveSetDocument) -> Result<Vec<Value>, Stop> {
    let mut locators = Vec::new();
    for locator in document.live_set().findall("Locators/Locators/Locator") {
        let time_raw = require_value(document, locator, "Time", "Locator")?;
        let id = parse_int(document, locator.get("Id").unwrap_or("0"), "Locator@Id")?;
        let time = parse_float(document, time_raw, "Locator/Time")?;
        let name = require_value(document, locator, "Name", "Locator")?;
        locators.push(json!({
            "id": id,
            "time": time,
            "name": name,
        }));
    }
    Ok(locators)
}

fn plugins_summary(document: &LiveSetDocument) -> Result<Vec<Value>, Stop> {
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for info in document.root.findall(".//PluginDesc/*") {
        let Some(name) = plugin_name(info) else {
            return Err(schema_unsupported(
                document,
                &format!("PluginDesc/{}", info.tag),
                "plug-in without a name",
            ));
        };
        *counts
            .entry((info.tag.clone(), name.to_string()))
            .or_insert(0) += 1;
    }
    Ok(counts
        .into_iter()
        .map(|((format, name), count)| {
            json!({
                "format": format,
                "name": name,
                "count": count,
            })
        })
        .collect())
}

pub fn inspect_live_set(document: &LiveSetDocument) -> Result<Map<String, Value>, Stop> {
    let (tracks, returns) = tracks_summary(document)?;
    let scenes_el = require(document, document.live_set(), "Scenes", "")?;
    let mut scenes = Vec::with_capacity(scenes_el.children.len());
    for (index, scene) in scenes_el.children.iter().enumerate() {
        let name = require_value(document, scene, "Name", "Scene")?;
        scenes.push(json!({ "index": index, "name": name }));
    }
    let song = song_summary(document)?;
    let locators = locators_summary(document)?;
    let plugins = plugins_summary(document)?;

    Ok(output::object(json!({
        "path": document.path_str,
        "version": document.version.to_payload(),
        "song": song,
        "tracks": tracks,
        "return_tracks": returns,
        "scenes": scenes,
        "locators": locators,
        "plugins": plugins,
    })))
}
