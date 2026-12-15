//! Arrangement automation writing & curve generation (`liveset/ops/automation.py`, `envelope_shapes.py`).

use std::f64::consts::{E, PI};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::model::{
    format_xml_number, parse_float, require, require_mut_by_path, require_value, track_name,
};
use super::super::xml::XmlNode;

pub const DEFAULT_EVENT_TIME: &str = "-63072000";
pub const TEMPO_MIN: f64 = 20.0;
pub const TEMPO_MAX: f64 = 999.0;

const TARGET_HINT: &str = "Use mixer.volume, mixer.pan, mixer.tempo (main track), send.<index> device.<index>.<ParameterTag> or device.<index>.param.<PluginParameterId>.";

pub fn is_regular_track_tag(tag: &str) -> bool {
    matches!(tag, "MidiTrack" | "AudioTrack" | "GroupTrack")
}

#[derive(Clone, Debug)]
pub enum AutomationScope {
    Track {
        index: Option<i64>,
        name: Option<String>,
    },
    Return {
        index: i64,
    },
    Main,
}

#[derive(Clone, Copy, Debug)]
pub enum OwnerRef {
    Main,
    TrackChild(usize),
}

impl OwnerRef {
    pub fn get<'a>(&self, document: &'a LiveSetDocument) -> &'a XmlNode {
        match self {
            OwnerRef::Main => document.live_set().find("MainTrack").unwrap(),
            OwnerRef::TrackChild(idx) => {
                &document.live_set().find("Tracks").unwrap().children[*idx]
            }
        }
    }

    pub fn get_mut<'a>(&self, document: &'a mut LiveSetDocument) -> &'a mut XmlNode {
        match self {
            OwnerRef::Main => document.live_set_mut().find_mut("MainTrack").unwrap(),
            OwnerRef::TrackChild(idx) => {
                &mut document.live_set_mut().find_mut("Tracks").unwrap().children[*idx]
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct AutomationPoint {
    pub time: f64,
    pub value: f64,
    pub curve_control_1_x: Option<f64>,
    pub curve_control_1_y: Option<f64>,
    pub curve_control_2_x: Option<f64>,
    pub curve_control_2_y: Option<f64>,
}

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

/// Device `device_index` of `DeviceChain/DeviceChain/Devices/*` in a track.
pub fn top_level_device(owner: &XmlNode, device_index: i64) -> Result<&XmlNode, Stop> {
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

/// The device `top_level_device` found, for writing.
pub fn top_level_device_mut(owner: &mut XmlNode, device_index: i64) -> Option<&mut XmlNode> {
    let tagged = |tag: &'static str| move |node: &&mut XmlNode| node.tag == tag;
    owner
        .children
        .iter_mut()
        .filter(tagged("DeviceChain"))
        .flat_map(|chain| chain.children.iter_mut().filter(tagged("DeviceChain")))
        .flat_map(|chain| chain.children.iter_mut().filter(tagged("Devices")))
        .flat_map(|devices| devices.children.iter_mut())
        .nth(usize::try_from(device_index).ok()?)
}

fn invalid_with_details(
    message: impl Into<String>,
    hint: &str,
    details: Map<String, Value>,
) -> Stop {
    AppError::with_code(
        "INVALID_ARGUMENT",
        message,
        Some(hint.to_string()),
        crate::errors::ExitCode::InvalidArgument,
        Some(details),
    )
    .into()
}

pub fn resolve_owner(
    document: &LiveSetDocument,
    scope: &AutomationScope,
) -> Result<(OwnerRef, Value), Stop> {
    let live_set = document.live_set();
    match scope {
        AutomationScope::Main => {
            require(document, live_set, "MainTrack", "")?;
            Ok((
                OwnerRef::Main,
                json!({ "kind": "main", "index": null, "name": null }),
            ))
        }
        AutomationScope::Return { index } => {
            let tracks_el = require(document, live_set, "Tracks", "")?;
            let candidates: Vec<(usize, &XmlNode)> = tracks_el
                .children
                .iter()
                .enumerate()
                .filter(|(_, t)| t.tag == "ReturnTrack")
                .collect();
            let idx_usize = usize::try_from(*index)
                .ok()
                .filter(|&i| i < candidates.len());
            let Some(i) = idx_usize else {
                let max_hint = candidates.len() as isize - 1;
                return Err(invalid(
                    format!("return track index out of range: {index}"),
                    &format!("Use a return track index from 'set inspect' (0..{max_hint})."),
                ));
            };
            let (child_idx, track) = candidates[i];
            let name = track_name(document, track)?;
            Ok((
                OwnerRef::TrackChild(child_idx),
                json!({ "kind": "return", "index": i, "name": name }),
            ))
        }
        AutomationScope::Track { index, name } => {
            let tracks_el = require(document, live_set, "Tracks", "")?;
            let candidates: Vec<(usize, &XmlNode)> = tracks_el
                .children
                .iter()
                .enumerate()
                .filter(|(_, t)| is_regular_track_tag(&t.tag))
                .collect();
            if let Some(target_name) = name {
                let mut matches = Vec::new();
                for (pos, (child_idx, track)) in candidates.iter().enumerate() {
                    if track_name(document, track)? == *target_name {
                        matches.push((pos, *child_idx, *track));
                    }
                }
                if matches.len() != 1 {
                    let shown = pystr::repr_str(target_name);
                    let msg = if matches.is_empty() {
                        format!("no track named {shown}")
                    } else {
                        format!("track name {shown} is ambiguous")
                    };
                    return Err(invalid(
                        msg,
                        "Use a unique name from 'set inspect', or --track-index.",
                    ));
                }
                let (pos, child_idx, track) = matches[0];
                let tname = track_name(document, track)?;
                return Ok((
                    OwnerRef::TrackChild(child_idx),
                    json!({ "kind": "track", "index": pos, "name": tname }),
                ));
            }
            let Some(raw_idx) = index else {
                return Err(Stop::Fallback);
            };
            let idx_usize = usize::try_from(*raw_idx)
                .ok()
                .filter(|&i| i < candidates.len());
            let Some(i) = idx_usize else {
                let max_hint = candidates.len() as isize - 1;
                return Err(invalid(
                    format!("track index out of range: {raw_idx}"),
                    &format!("Use a track index from 'set inspect' (0..{max_hint})."),
                ));
            };
            let (child_idx, track) = candidates[i];
            let tname = track_name(document, track)?;
            Ok((
                OwnerRef::TrackChild(child_idx),
                json!({ "kind": "track", "index": i, "name": tname }),
            ))
        }
    }
}

fn is_on_off(parameter: &XmlNode) -> bool {
    if parameter.child("MidiCCOnOffThresholds").is_some() {
        return true;
    }
    parameter
        .child("Manual")
        .and_then(|m| m.get("Value"))
        .is_some_and(|v| v == "true" || v == "false")
}

fn is_modulatable(parameter: &XmlNode) -> bool {
    parameter
        .children
        .iter()
        .any(|c| c.tag.ends_with("ModulationTarget"))
}

fn is_float_parameter(parameter: &XmlNode) -> bool {
    parameter.child("Manual").is_some()
        && parameter.child("AutomationTarget").is_some()
        && parameter.child("MidiControllerRange").is_some()
        && is_modulatable(parameter)
        && !is_on_off(parameter)
}

fn device_parameter_error(device: &XmlNode, tag: &str) -> Result<Stop, Stop> {
    let parameter = device.find(tag);
    let available: Vec<&str> = device
        .children
        .iter()
        .filter(|c| is_float_parameter(c))
        .map(|c| c.tag.as_str())
        .collect();
    let hint = "Pick a continuous parameter tag listed in details.available_parameters.";
    if parameter.is_none_or(|p| p.child("AutomationTarget").is_none()) {
        let shown = pystr::repr_ascii(tag).ok_or(Stop::Fallback)?;
        return Ok(invalid_with_details(
            format!("no automatable parameter {shown} on {}", device.tag),
            hint,
            output::object(json!({ "available_parameters": available })),
        ));
    }
    let param = parameter.unwrap();
    if is_on_off(param) {
        return Ok(invalid(
            format!("{tag} is an on/off parameter, which is not supported"),
            hint,
        ));
    }
    if param.child("MidiControllerRange").is_none() {
        return Ok(invalid(
            format!("{tag} has no value range in the set"),
            hint,
        ));
    }
    Ok(invalid(
        format!("{tag} is a choice parameter, which is not supported"),
        hint,
    ))
}

fn plugin_parameter<'a>(device: &'a XmlNode, raw_id: &str) -> Result<(&'a XmlNode, String), Stop> {
    let hint = "Configure it first with 'set plugins configure', then use the target it reports.";
    if !matches!(device.tag.as_str(), "PluginDevice" | "AuPluginDevice") {
        return Err(invalid(
            format!("{} is not a plug-in device", device.tag),
            "Use device.<index>.<Tag>.",
        ));
    }
    if raw_id.is_empty() || !raw_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid(
            format!(
                "plug-in parameter ID must be a number, got {}",
                pystr::repr_str(raw_id)
            ),
            hint,
        ));
    }
    for slot in device.findall("ParameterList/*") {
        if slot.child("ParameterId").and_then(|el| el.get("Value")) != Some(raw_id) {
            continue;
        }
        let label = slot
            .child("ParameterName")
            .map_or(raw_id, |name| name.get("Value").unwrap_or(raw_id))
            .to_string();
        return match slot.child("ParameterValue") {
            Some(value) if is_float_parameter(value) => Ok((value, label)),
            _ => Err(invalid(
                format!(
                    "plug-in parameter {} is not continuous, which is not supported",
                    pystr::repr_str(&label)
                ),
                hint,
            )),
        };
    }
    Err(invalid(
        format!("plug-in parameter {raw_id} is not configured on this device"),
        hint,
    ))
}

fn device_parameter<'a>(owner: &'a XmlNode, target: &str) -> Result<(&'a XmlNode, String), Stop> {
    let parts: Vec<&str> = target.splitn(3, '.').collect();
    if parts.len() != 3
        || parts[1].is_empty()
        || !parts[1].bytes().all(|b| b.is_ascii_digit())
        || parts[2].is_empty()
    {
        let shown = pystr::repr_ascii(target).ok_or(Stop::Fallback)?;
        return Err(invalid(format!("unknown target {shown}"), TARGET_HINT));
    }
    let index: i64 = parts[1].parse().map_err(|_| Stop::Fallback)?;
    let device = top_level_device(owner, index)?;
    if let Some(raw_id) = parts[2].strip_prefix("param.") {
        return plugin_parameter(device, raw_id);
    }
    if parts[2].contains(['[', '@', '*']) || parts[2].contains("//") {
        return Err(Stop::Fallback);
    }
    let parameter = device.find(parts[2]);
    match parameter {
        Some(p) if is_float_parameter(p) => Ok((p, p.tag.clone())),
        _ => Err(device_parameter_error(device, parts[2])?),
    }
}

fn send_parameter<'a>(owner: &'a XmlNode, target: &str) -> Result<&'a XmlNode, Stop> {
    let raw = target.strip_prefix("send.").unwrap_or("");
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        let shown = pystr::repr_ascii(target).ok_or(Stop::Fallback)?;
        return Err(invalid(format!("unknown target {shown}"), TARGET_HINT));
    }
    let holders = owner.findall("DeviceChain/Mixer/Sends/TrackSendHolder");
    let index: usize = raw.parse().map_err(|_| Stop::Fallback)?;
    if index >= holders.len() {
        let max_hint = holders.len() as isize - 1;
        return Err(invalid(
            format!("send index out of range: {raw}"),
            &format!("Use a return track index from 'set inspect' (0..{max_hint})."),
        ));
    }
    holders[index].child("Send").ok_or(Stop::Fallback)
}

pub fn resolve_parameter<'a>(
    document: &LiveSetDocument,
    owner: &'a XmlNode,
    scope: &AutomationScope,
    target: &str,
) -> Result<(&'a XmlNode, String), Stop> {
    let mixer_sub = match target {
        "mixer.volume" => Some("Volume"),
        "mixer.pan" => Some("Pan"),
        "mixer.tempo" => Some("Tempo"),
        _ => None,
    };
    if let Some(tag) = mixer_sub {
        if target == "mixer.tempo" && !matches!(scope, AutomationScope::Main) {
            return Err(invalid(
                "mixer.tempo is available only on the main track",
                "Pass --main.",
            ));
        }
        let mixer = require(
            document,
            owner,
            &format!("DeviceChain/Mixer/{tag}"),
            &owner.tag,
        )?;
        return Ok((mixer, mixer.tag.clone()));
    }
    if target.starts_with("send.") {
        let send = send_parameter(owner, target)?;
        return Ok((send, send.tag.clone()));
    }
    if target.starts_with("device.") {
        return device_parameter(owner, target);
    }
    let shown = pystr::repr_ascii(target).ok_or(Stop::Fallback)?;
    Err(invalid(format!("unknown target {shown}"), TARGET_HINT))
}

fn value_range(document: &LiveSetDocument, parameter: &XmlNode) -> Result<(f64, f64), Stop> {
    if parameter.tag == "Tempo" {
        return Ok((TEMPO_MIN, TEMPO_MAX));
    }
    let min_raw = require_value(
        document,
        parameter,
        "MidiControllerRange/Min",
        &parameter.tag,
    )?;
    let max_raw = require_value(
        document,
        parameter,
        "MidiControllerRange/Max",
        &parameter.tag,
    )?;
    let where_range = format!("{}/MidiControllerRange", parameter.tag);
    let low = parse_float(document, min_raw, &where_range)?;
    let high = parse_float(document, max_raw, &where_range)?;
    Ok((low, high))
}

fn validate_points(points: &[AutomationPoint], low: f64, high: f64) -> Result<(), Stop> {
    let mut previous: Option<f64> = None;
    for (index, point) in points.iter().enumerate() {
        let time = point.time;
        let value = point.value;
        if time < 0.0 {
            return Err(invalid(
                format!("points[{index}] time must be >= 0"),
                "Use beat times from 0.",
            ));
        }
        if previous.is_some_and(|prev| time <= prev) {
            return Err(invalid(
                format!("point times must be strictly increasing (points[{index}])"),
                "Sort the points by time and drop duplicates.",
            ));
        }
        if !(low..=high).contains(&value) {
            return Err(invalid(
                format!(
                    "points[{index}] value {} out of range [{}, {}]",
                    pystr::format_py_float(value),
                    pystr::format_py_float(low),
                    pystr::format_py_float(high),
                ),
                "Use Live's internal parameter value within the parameter's range.",
            ));
        }
        previous = Some(time);
    }
    Ok(())
}

fn replace_lane(
    document: &LiveSetDocument,
    envelopes: &mut XmlNode,
    target_id: &str,
) -> Result<usize, Stop> {
    let mut replaced = 0;
    let mut keep = Vec::with_capacity(envelopes.children.len());
    for envelope in envelopes.children.drain(..) {
        let matches = envelope
            .find("EnvelopeTarget/PointeeId")
            .and_then(|el| el.get("Value"))
            .is_some_and(|v| v == target_id);
        if !matches {
            keep.push(envelope);
            continue;
        }
        let mut count = 0;
        for event in envelope.findall("Automation/Events/*") {
            let t = parse_float(
                document,
                event.get("Time").unwrap_or("0"),
                "AutomationEnvelope/Time",
            )?;
            if t >= 0.0 {
                count += 1;
            }
        }
        replaced = count;
    }
    envelopes.children = keep;
    Ok(replaced)
}

fn append_lane(
    envelopes: &mut XmlNode,
    target_id: &str,
    points: &[AutomationPoint],
) -> Result<(), Stop> {
    let mut max_id: Option<i64> = None;
    for env in &envelopes.children {
        let raw = env.get("Id").unwrap_or("0");
        let pystr::IntParse::Value(id) = pystr::parse_int(raw) else {
            return Err(Stop::Fallback);
        };
        max_id = Some(max_id.map_or(id, |m| m.max(id)));
    }
    let next_id = max_id.map_or(0, |m| m + 1);

    let envelope = envelopes.sub_element("AutomationEnvelope");
    envelope.set("Id", next_id.to_string());
    let env_target = envelope.sub_element("EnvelopeTarget");
    let pointee = env_target.sub_element("PointeeId");
    pointee.set("Value", target_id);

    let automation = envelope.sub_element("Automation");
    let events = automation.sub_element("Events");

    let default_ev = events.sub_element("FloatEvent");
    default_ev.set("Id", "0");
    default_ev.set("Time", DEFAULT_EVENT_TIME);
    default_ev.set("Value", format_xml_number(points[0].value)?);

    for (idx, pt) in points.iter().enumerate() {
        let event_id = idx + 1;
        let ev = events.sub_element("FloatEvent");
        ev.set("Id", event_id.to_string());
        ev.set("Time", format_xml_number(pt.time)?);
        ev.set("Value", format_xml_number(pt.value)?);
        if let Some(v) = pt.curve_control_1_x {
            ev.set("CurveControl1X", format_xml_number(v)?);
        }
        if let Some(v) = pt.curve_control_1_y {
            ev.set("CurveControl1Y", format_xml_number(v)?);
        }
        if let Some(v) = pt.curve_control_2_x {
            ev.set("CurveControl2X", format_xml_number(v)?);
        }
        if let Some(v) = pt.curve_control_2_y {
            ev.set("CurveControl2Y", format_xml_number(v)?);
        }
    }
    Ok(())
}

pub fn write_automation(
    document: &mut LiveSetDocument,
    scope: &AutomationScope,
    target: &str,
    points: &[AutomationPoint],
) -> Result<Map<String, Value>, Stop> {
    let (owner_ref, scope_payload) = resolve_owner(document, scope)?;
    let (param_tag, target_id, low, high) = {
        let owner = owner_ref.get(document);
        let (parameter, label) = resolve_parameter(document, owner, scope, target)?;
        let (low, high) = value_range(document, parameter)?;
        validate_points(points, low, high)?;
        require(document, owner, "AutomationEnvelopes/Envelopes", &owner.tag)?;
        let target_id = require(document, parameter, "AutomationTarget", &parameter.tag)?
            .get("Id")
            .unwrap_or("")
            .to_string();
        (label, target_id, low, high)
    };
    let _ = (low, high);

    // Mutate after all validation passes.
    let mut owner_clone = owner_ref.get(document).clone();
    let owner_tag = owner_clone.tag.clone();
    let envelopes = require_mut_by_path(
        &document.path_str,
        &mut owner_clone,
        "AutomationEnvelopes/Envelopes",
        &owner_tag,
    )?;
    let replaced = replace_lane(document, envelopes, &target_id)?;
    append_lane(envelopes, &target_id, points)?;
    *owner_ref.get_mut(document) = owner_clone;

    Ok(output::object(json!({
        "scope": scope_payload,
        "target": target,
        "parameter": param_tag,
        "point_count": points.len(),
        "replaced_point_count": replaced,
    })))
}

pub fn generate_shape_points(
    shape: &str,
    from_value: f64,
    to_value: f64,
    start: f64,
    length: f64,
    resolution: i64,
    rate: f64,
) -> Result<Vec<AutomationPoint>, Stop> {
    let hint = "Check --shape, --length, and --resolution.";
    if !matches!(shape, "ramp" | "exp" | "scurve" | "lfo-sine" | "lfo-square") {
        let shown = pystr::repr_ascii(shape).ok_or(Stop::Fallback)?;
        return Err(invalid(format!("Unknown envelope shape: {shown}"), hint));
    }
    if resolution < 1 {
        return Err(invalid("resolution must be >= 1", hint));
    }
    if length <= 0.0 {
        return Err(invalid("length must be > 0", hint));
    }
    if resolution > 100_000 {
        return Err(Stop::Fallback);
    }

    let res = resolution as usize;
    let periodic = matches!(shape, "lfo-sine" | "lfo-square");
    let mut points = Vec::with_capacity(res);
    for index in 0..res {
        let t_norm = if res == 1 {
            0.0
        } else if periodic {
            index as f64 / res as f64
        } else {
            index as f64 / (res - 1) as f64
        };
        let time = start + length * t_norm;
        let value = match shape {
            "lfo-sine" => {
                let phase = (t_norm * rate).rem_euclid(1.0);
                let mid = (from_value + to_value) / 2.0;
                let amplitude = (to_value - from_value) / 2.0;
                mid + amplitude * (2.0 * PI * phase).sin()
            }
            "lfo-square" => {
                let phase = (t_norm * rate).rem_euclid(1.0);
                if phase < 0.5 { from_value } else { to_value }
            }
            "ramp" => from_value + (to_value - from_value) * t_norm,
            "exp" => {
                let fraction = (t_norm.exp() - 1.0) / (E - 1.0);
                from_value + (to_value - from_value) * fraction
            }
            "scurve" => {
                let fraction = t_norm * t_norm * (3.0 - 2.0 * t_norm);
                from_value + (to_value - from_value) * fraction
            }
            _ => unreachable!(),
        };
        if !time.is_finite() || !value.is_finite() {
            return Err(Stop::Fallback);
        }
        points.push(AutomationPoint {
            time,
            value,
            curve_control_1_x: None,
            curve_control_1_y: None,
            curve_control_2_x: None,
            curve_control_2_y: None,
        });
    }
    Ok(points)
}

pub fn generate_curved_shape_points(
    shape: &str,
    from_value: f64,
    to_value: f64,
    start: f64,
    length: f64,
) -> Result<Vec<AutomationPoint>, Stop> {
    let hint = "Check --shape, --length, and --resolution.";
    let (c1x, c1y, c2x, c2y) = match shape {
        "ramp" => (0.5, 0.5, 0.5, 0.5),
        "exp" => (0.75, 0.0, 1.0, 0.25),
        "scurve" => (0.5, 0.0, 0.5, 1.0),
        _ => {
            let shown = pystr::repr_ascii(shape).ok_or(Stop::Fallback)?;
            return Err(invalid(
                format!(
                    "Curved mode does not support shape {shown} (supported: exp, ramp, scurve)"
                ),
                hint,
            ));
        }
    };
    if length <= 0.0 {
        return Err(invalid("length must be > 0", hint));
    }
    if !(start + length).is_finite() {
        return Err(Stop::Fallback);
    }
    Ok(vec![
        AutomationPoint {
            time: start,
            value: from_value,
            curve_control_1_x: Some(c1x),
            curve_control_1_y: Some(c1y),
            curve_control_2_x: Some(c2x),
            curve_control_2_y: Some(c2y),
        },
        AutomationPoint {
            time: start + length,
            value: to_value,
            curve_control_1_x: None,
            curve_control_1_y: None,
            curve_control_2_x: None,
            curve_control_2_y: None,
        },
    ])
}

pub fn parse_points_json(points_json: &str) -> Result<Vec<AutomationPoint>, Stop> {
    let items = crate::notes::parse_envelope_points_json(points_json, true)?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().ok_or(Stop::Fallback)?;
        let time = obj
            .get("time")
            .and_then(Value::as_f64)
            .ok_or(Stop::Fallback)?;
        let value = obj
            .get("value")
            .and_then(Value::as_f64)
            .ok_or(Stop::Fallback)?;
        out.push(AutomationPoint {
            time,
            value,
            curve_control_1_x: obj.get("curve_control_1_x").and_then(Value::as_f64),
            curve_control_1_y: obj.get("curve_control_1_y").and_then(Value::as_f64),
            curve_control_2_x: obj.get("curve_control_2_x").and_then(Value::as_f64),
            curve_control_2_y: obj.get("curve_control_2_y").and_then(Value::as_f64),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liveset::document::load_live_set;
    use std::path::Path;

    #[test]
    fn unknown_non_ascii_track_name_is_invalid_argument() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("rust/fixtures/Song.als");
        let doc = load_live_set(&fixture.to_string_lossy()).ok().unwrap();
        let scope = AutomationScope::Track {
            index: None,
            name: Some("없는트랙".to_string()),
        };
        match resolve_owner(&doc, &scope) {
            Err(Stop::Error(error)) => {
                assert_eq!(error.code, "INVALID_ARGUMENT");
                assert_eq!(error.message, "no track named '없는트랙'");
            }
            _ => panic!("expected INVALID_ARGUMENT"),
        }
    }

    fn plugin_doc() -> LiveSetDocument {
        let float_slot = concat!(
            r#"<PluginFloatParameter Id="0"><ParameterName Value="Cutoff"/><ParameterId Value="45"/>"#,
            r#"<ParameterValue><Manual Value="0.5"/><MidiControllerRange><Min Value="0"/>"#,
            r#"<Max Value="1"/></MidiControllerRange><AutomationTarget Id="5000"/>"#,
            r#"<ModulationTarget Id="5001"/></ParameterValue></PluginFloatParameter>"#,
        );
        let enum_slot = concat!(
            r#"<PluginEnumParameter Id="1"><ParameterName Value="Mode"/><ParameterId Value="7"/>"#,
            r#"<ParameterValue><Manual Value="1"/><AutomationTarget Id="5002"/></ParameterValue>"#,
            r#"</PluginEnumParameter>"#,
        );
        crate::liveset::document::from_xml(&format!(
            concat!(
                r#"<Ableton><LiveSet><Tracks><MidiTrack Id="10"><Name><EffectiveName Value="Synth"/>"#,
                r#"<UserName Value=""/></Name><AutomationEnvelopes><Envelopes/></AutomationEnvelopes>"#,
                r#"<DeviceChain><DeviceChain><Devices><PluginDevice Id="0"><ParameterList>{}{}"#,
                r#"</ParameterList></PluginDevice><Eq8 Id="1"/></Devices></DeviceChain></DeviceChain>"#,
                r#"</MidiTrack></Tracks></LiveSet></Ableton>"#,
            ),
            float_slot, enum_slot
        ))
    }

    fn point(time: f64, value: f64) -> AutomationPoint {
        AutomationPoint {
            time,
            value,
            curve_control_1_x: None,
            curve_control_1_y: None,
            curve_control_2_x: None,
            curve_control_2_y: None,
        }
    }

    #[test]
    fn plugin_parameter_targets_need_a_configured_continuous_slot() {
        let scope = AutomationScope::Track {
            index: Some(0),
            name: None,
        };
        let mut doc = plugin_doc();
        let points = [point(0.0, 0.2), point(4.0, 1.0)];
        let result = write_automation(&mut doc, &scope, "device.0.param.45", &points)
            .ok()
            .unwrap();
        assert_eq!(result["parameter"], "Cutoff");
        let pointee = doc
            .root
            .find(".//AutomationEnvelope/EnvelopeTarget/PointeeId")
            .unwrap();
        assert_eq!(pointee.get("Value"), Some("5000"));

        for (target, message) in [
            (
                "device.0.param.46",
                "plug-in parameter 46 is not configured on this device",
            ),
            (
                "device.0.param.7",
                "plug-in parameter 'Mode' is not continuous, which is not supported",
            ),
            (
                "device.0.param.²",
                "plug-in parameter ID must be a number, got '²'",
            ),
            ("device.1.param.1", "Eq8 is not a plug-in device"),
            ("device.2.param.1", "device index out of range: 2"),
        ] {
            match write_automation(&mut doc, &scope, target, &points) {
                Err(Stop::Error(error)) => {
                    assert_eq!(error.code, "INVALID_ARGUMENT");
                    assert_eq!(error.message, message);
                }
                _ => panic!("expected INVALID_ARGUMENT for {target}"),
            }
        }
    }
}
