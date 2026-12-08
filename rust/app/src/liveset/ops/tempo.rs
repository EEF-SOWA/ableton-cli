//! Write manual tempo and optionally retime arrangement (`liveset/ops/tempo.py`).

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;

use super::super::document::LiveSetDocument;
use super::super::model::{
    envelope_events_by_target, format_py_g, format_xml_number, parse_float, require,
    require_mut_by_path, require_value, track_name,
};
use super::super::xml::XmlNode;

pub const MIN_BPM: f64 = 20.0;
pub const MAX_BPM: f64 = 999.0;
const TEMPO_PATH: &str = "MainTrack/DeviceChain/Mixer/Tempo";

const CLIP_LANES: [&str; 3] = [
    "DeviceChain/MainSequencer/Sample/ArrangerAutomation/Events/AudioClip",
    "DeviceChain/MainSequencer/ClipTimeable/ArrangerAutomation/Events/MidiClip",
    "TakeLanes/TakeLanes/TakeLane/ClipAutomation/Events/*",
];

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

fn effective_tempo(
    document: &LiveSetDocument,
    events: &[&XmlNode],
    manual: &str,
) -> Result<f64, Stop> {
    let mut defaults = Vec::new();
    for &event in events {
        let time = parse_float(
            document,
            event.get("Time").unwrap_or("0"),
            &format!("{TEMPO_PATH}/Envelope/Time"),
        )?;
        if time < 0.0 {
            defaults.push(event);
        }
    }
    if defaults.is_empty() {
        return parse_float(document, manual, &format!("{TEMPO_PATH}/Manual"));
    }
    let raw = defaults[0].get("Value").unwrap_or(manual);
    parse_float(document, raw, &format!("{TEMPO_PATH}/Envelope/Default"))
}

fn overlaps(spans: &[(f64, f64)]) -> usize {
    let mut ordered = spans.to_vec();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    ordered
        .windows(2)
        .filter(|w| w[0].1 > w[1].0 + 1e-9)
        .count()
}

struct RetimePlan {
    audio_clips: usize,
    midi_clips: usize,
    locators: usize,
    automation_events: usize,
    warped_clips: Vec<Value>,
    warnings: Vec<&'static str>,
}

fn plan_retime(
    document: &LiveSetDocument,
    old_bpm: f64,
    new_bpm: f64,
    anchor_beat: f64,
    anchor_to: f64,
) -> Result<RetimePlan, Stop> {
    let move_beat = |old: f64| -> f64 { anchor_to + (old - anchor_beat) * new_bpm / old_bpm };

    let mut moved_times: Vec<f64> = Vec::new();
    let mut audio_clips = 0usize;
    let mut midi_clips = 0usize;
    let mut locators = 0usize;
    let mut automation_events = 0usize;
    let mut warped_clips = Vec::new();
    let mut overlap_delta = 0usize;

    for track in document.live_set().findall("Tracks/*") {
        for lane in CLIP_LANES {
            let mut old_spans: Vec<(f64, f64)> = Vec::new();
            let mut new_spans: Vec<(f64, f64)> = Vec::new();
            for clip in track.findall(lane) {
                let where_ctx = format!("{}/{}", track.tag, clip.tag);
                let time = parse_float(document, clip.get("Time").unwrap_or(""), &where_ctx)?;
                moved_times.push(move_beat(time));
                let start_raw = require_value(document, clip, "CurrentStart", &where_ctx)?;
                let start_old =
                    parse_float(document, start_raw, &format!("{where_ctx}/CurrentStart"))?;
                let end_raw = require_value(document, clip, "CurrentEnd", &where_ctx)?;
                let end_old = parse_float(document, end_raw, &format!("{where_ctx}/CurrentEnd"))?;

                let is_midi = clip.tag == "MidiClip";
                if is_midi {
                    midi_clips += 1;
                } else {
                    audio_clips += 1;
                }
                old_spans.push((time, end_old));
                let is_warped =
                    is_midi || require_value(document, clip, "IsWarped", &where_ctx)? == "true";
                if is_warped {
                    let shift = move_beat(time) - time;
                    let _ = start_old + shift;
                    new_spans.push((move_beat(time), end_old + shift));
                    if !is_midi {
                        let clip_name = require_value(document, clip, "Name", &where_ctx)?;
                        warped_clips.push(json!({
                            "track": track_name(document, track)?,
                            "clip": clip_name,
                        }));
                    }
                } else {
                    moved_times.push(move_beat(start_old));
                    moved_times.push(move_beat(end_old));
                    new_spans.push((move_beat(time), move_beat(end_old)));
                }
            }
            let diff = overlaps(&new_spans).saturating_sub(overlaps(&old_spans));
            overlap_delta += diff;
        }
    }

    for locator in document.live_set().findall("Locators/Locators/Locator") {
        let raw = require_value(document, locator, "Time", "Locator")?;
        let t = parse_float(document, raw, "Locator/Time")?;
        moved_times.push(move_beat(t));
        locators += 1;
    }

    for events in envelope_events_by_target(&document.root).values() {
        for event in events {
            let t = parse_float(
                document,
                event.get("Time").unwrap_or(""),
                &format!("{}@Time", event.tag),
            )?;
            if t >= 0.0 {
                moved_times.push(move_beat(t));
                automation_events += 1;
            }
        }
    }

    if overlap_delta > 0 {
        return Err(invalid(
            format!(
                "{overlap_delta} arrangement clips would overlap their neighbour after the move"
            ),
            "MIDI and warped clips keep their beat length; shorten them or space them out first.",
        ));
    }

    let negative: Vec<f64> = moved_times.into_iter().filter(|&t| t < 0.0).collect();
    if !negative.is_empty() {
        let lowest = negative.iter().copied().fold(f64::INFINITY, f64::min);
        return Err(invalid(
            format!(
                "{} times would land before beat 0 (lowest {})",
                negative.len(),
                format_py_g(lowest)?
            ),
            "Raise --anchor-to, or lower --anchor-beat, so everything stays at or after beat 0.",
        ));
    }

    let mut warnings = Vec::new();
    if midi_clips > 0 {
        warnings.push(
            "MIDI clips keep their length in beats; only their start was moved, so notes play at the new tempo.",
        );
    }
    if !warped_clips.is_empty() {
        warnings.push(
            "Warped audio clips keep their length in beats and follow the new tempo; only their start was moved.",
        );
    }

    Ok(RetimePlan {
        audio_clips,
        midi_clips,
        locators,
        automation_events,
        warped_clips,
        warnings,
    })
}

fn collect_last_envelope_indices(root: &XmlNode) -> HashMap<String, usize> {
    let mut last_idx = HashMap::new();
    for (idx, env) in root.iter_tag("AutomationEnvelope").into_iter().enumerate() {
        if let Some(target) = env.find("EnvelopeTarget/PointeeId")
            && env.find("Automation/Events").is_some()
        {
            let key = target.get("Value").unwrap_or("").to_string();
            last_idx.insert(key, idx);
        }
    }
    last_idx
}

fn apply_retime_node(
    node: &mut XmlNode,
    old_bpm: f64,
    new_bpm: f64,
    anchor_beat: f64,
    anchor_to: f64,
    target_indices: &HashMap<String, usize>,
    env_counter: &mut usize,
) -> Result<(), Stop> {
    let move_beat = |old: f64| -> f64 { anchor_to + (old - anchor_beat) * new_bpm / old_bpm };

    if node.tag == "AutomationEnvelope" {
        let idx = *env_counter;
        *env_counter += 1;
        let matches_last = node
            .find("EnvelopeTarget/PointeeId")
            .and_then(|el| el.get("Value"))
            .is_some_and(|key| target_indices.get(key) == Some(&idx));
        if matches_last && let Some(events) = node.find_mut("Automation/Events") {
            for event in &mut events.children {
                if let Some(raw) = event.get("Time")
                    && let Ok(t) = raw.trim().parse::<f64>()
                    && t >= 0.0
                {
                    event.set("Time", format_xml_number(move_beat(t))?);
                }
            }
        }
    }

    for child in &mut node.children {
        apply_retime_node(
            child,
            old_bpm,
            new_bpm,
            anchor_beat,
            anchor_to,
            target_indices,
            env_counter,
        )?;
    }
    Ok(())
}

fn apply_retime(
    document: &mut LiveSetDocument,
    old_bpm: f64,
    new_bpm: f64,
    anchor_beat: f64,
    anchor_to: f64,
) -> Result<(), Stop> {
    let move_beat = |old: f64| -> f64 { anchor_to + (old - anchor_beat) * new_bpm / old_bpm };
    let target_indices = collect_last_envelope_indices(&document.root);
    let mut env_counter = 0usize;
    apply_retime_node(
        &mut document.root,
        old_bpm,
        new_bpm,
        anchor_beat,
        anchor_to,
        &target_indices,
        &mut env_counter,
    )?;

    let live_set = document.live_set_mut();
    if let Some(tracks) = live_set.child_mut("Tracks") {
        for track in &mut tracks.children {
            for lane_path in [
                "DeviceChain/MainSequencer/Sample/ArrangerAutomation/Events",
                "DeviceChain/MainSequencer/ClipTimeable/ArrangerAutomation/Events",
            ] {
                let expected_tag = if lane_path.contains("/Sample/") {
                    Some("AudioClip")
                } else {
                    Some("MidiClip")
                };
                if let Some(events) = track.find_mut(lane_path) {
                    for clip in &mut events.children {
                        if expected_tag.is_some_and(|t| clip.tag == t) {
                            retime_clip(clip, &move_beat)?;
                        }
                    }
                }
            }
            if let Some(take_lanes) = track.find_mut("TakeLanes/TakeLanes") {
                for take_lane in &mut take_lanes.children {
                    if take_lane.tag != "TakeLane" {
                        continue;
                    }
                    if let Some(events) = take_lane.find_mut("ClipAutomation/Events") {
                        for clip in &mut events.children {
                            retime_clip(clip, &move_beat)?;
                        }
                    }
                }
            }
        }
    }
    if let Some(locators) = live_set.find_mut("Locators/Locators") {
        for loc in &mut locators.children {
            if loc.tag == "Locator"
                && let Some(time_el) = loc.child_mut("Time")
                && let Some(raw) = time_el.get("Value")
            {
                let old: f64 = raw.trim().parse().map_err(|_| Stop::Fallback)?;
                time_el.set("Value", format_xml_number(move_beat(old))?);
            }
        }
    }
    Ok(())
}

fn retime_clip(clip: &mut XmlNode, move_beat: &dyn Fn(f64) -> f64) -> Result<(), Stop> {
    let time: f64 = clip
        .get("Time")
        .and_then(|s| s.trim().parse().ok())
        .ok_or(Stop::Fallback)?;
    let start_old: f64 = clip
        .child("CurrentStart")
        .and_then(|e| e.get("Value"))
        .and_then(|s| s.trim().parse().ok())
        .ok_or(Stop::Fallback)?;
    let end_old: f64 = clip
        .child("CurrentEnd")
        .and_then(|e| e.get("Value"))
        .and_then(|s| s.trim().parse().ok())
        .ok_or(Stop::Fallback)?;
    let is_warped = clip.tag == "MidiClip"
        || clip
            .child("IsWarped")
            .and_then(|e| e.get("Value"))
            .is_some_and(|v| v == "true");

    let moved_time = move_beat(time);
    clip.set("Time", format_xml_number(moved_time)?);
    if is_warped {
        let shift = moved_time - time;
        clip.child_mut("CurrentStart")
            .unwrap()
            .set("Value", format_xml_number(start_old + shift)?);
        clip.child_mut("CurrentEnd")
            .unwrap()
            .set("Value", format_xml_number(end_old + shift)?);
    } else {
        clip.child_mut("CurrentStart")
            .unwrap()
            .set("Value", format_xml_number(move_beat(start_old))?);
        clip.child_mut("CurrentEnd")
            .unwrap()
            .set("Value", format_xml_number(move_beat(end_old))?);
    }
    Ok(())
}

fn update_tempo_envelope_events(root: &mut XmlNode, target_id: &str, formatted_bpm: &str) {
    for child in &mut root.children {
        if child.tag == "AutomationEnvelope"
            && child
                .find("EnvelopeTarget/PointeeId")
                .and_then(|e| e.get("Value"))
                .is_some_and(|v| v == target_id)
            && let Some(events) = child.find_mut("Automation/Events")
        {
            for ev in &mut events.children {
                ev.set("Value", formatted_bpm);
            }
        }
        update_tempo_envelope_events(child, target_id, formatted_bpm);
    }
}

pub fn write_tempo(
    document: &mut LiveSetDocument,
    bpm: f64,
    keep_seconds: bool,
    anchor_beat: f64,
    anchor_to: Option<f64>,
) -> Result<Map<String, Value>, Stop> {
    if !bpm.is_finite() || !(MIN_BPM..=MAX_BPM).contains(&bpm) {
        return Err(invalid(
            format!(
                "bpm must be in [{}, {}], got {}",
                format_py_g(MIN_BPM)?,
                format_py_g(MAX_BPM)?,
                format_py_g(bpm)?
            ),
            "Pass a tempo inside Live's supported range.",
        ));
    }

    let (previous, target_id) = {
        let parameter = require(document, document.live_set(), TEMPO_PATH, "")?;
        let target_id = require(document, parameter, "AutomationTarget", TEMPO_PATH)?
            .get("Id")
            .unwrap_or("")
            .to_string();
        let envelopes = envelope_events_by_target(&document.root);
        let events = envelopes.get(&target_id).map(Vec::as_slice).unwrap_or(&[]);
        if events.len() > 1 {
            return Err(invalid(
                "tempo is automated in this set, so the manual value would not change playback",
                "Remove the tempo envelope in Live, or shape it with 'set automation write --main --target mixer.tempo'.",
            ));
        }
        let manual = require_value(document, parameter, "Manual", TEMPO_PATH)?;
        let previous = effective_tempo(document, events, manual)?;
        (previous, target_id)
    };

    let mut summary = output::object(json!({
        "tempo": bpm,
        "previous_tempo": previous,
        "tempo_automated": false,
    }));

    if keep_seconds {
        let target = anchor_to.unwrap_or(anchor_beat);
        if !anchor_beat.is_finite() || !target.is_finite() {
            return Err(invalid(
                "--anchor-beat and --anchor-to must be finite numbers",
                "Pass finite beat values.",
            ));
        }
        let plan = plan_retime(document, previous, bpm, anchor_beat, target)?;
        apply_retime(document, previous, bpm, anchor_beat, target)?;
        summary.insert("keep_seconds".into(), json!(true));
        summary.insert("anchor_beat".into(), json!(anchor_beat));
        summary.insert("anchor_to".into(), json!(target));
        summary.insert("moved_audio_clips".into(), json!(plan.audio_clips));
        summary.insert("moved_midi_clips".into(), json!(plan.midi_clips));
        summary.insert("moved_locators".into(), json!(plan.locators));
        summary.insert(
            "moved_automation_events".into(),
            json!(plan.automation_events),
        );
        summary.insert("warped_clips".into(), Value::Array(plan.warped_clips));
        summary.insert("warnings".into(), json!(plan.warnings));
    }

    let formatted_bpm = format_py_g(bpm)?;
    let doc_path = document.path_str.clone();
    let manual_el = require_mut_by_path(
        &doc_path,
        document.live_set_mut(),
        &format!("{TEMPO_PATH}/Manual"),
        "",
    )?;
    manual_el.set("Value", &formatted_bpm);
    update_tempo_envelope_events(&mut document.root, &target_id, &formatted_bpm);

    Ok(summary)
}
