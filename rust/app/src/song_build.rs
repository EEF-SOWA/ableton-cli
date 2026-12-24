//! Declarative song spec compiler producing idempotent batch steps, as in
//! `src/ableton_cli/song_build.py` and `src/ableton_cli/pattern_notation.py`.

use std::collections::HashMap;
use std::fs;

use serde_json::{Map, Value, json};

use crate::clip_theory::pattern::{MAX_NATIVE_NESTING, MAX_NATIVE_REPEAT};
use crate::errors::{AppError, Stop};
use crate::notes::py_json_decode_msg;
use crate::pystr;
use crate::remix::harmony::{self, HarmonyFailure};
use crate::remix::music_theory::{self, bjorklund, rotate_pattern};
use crate::remix::pyrand::{PyRandom, round6};
use crate::remote::py_truthy;

const SPEC_LOAD_HINT: &str = "Pass a valid JSON or TOML song spec.";
const SPEC_COMPILE_HINT: &str = "Check tracks, scenes, and clips in spec.";
const OCTAVE_OFFSET: i64 = 2; // Ableton convention: C3 == MIDI 60.

fn song_build_err(message: impl Into<String>) -> Stop {
    AppError::invalid_argument(message, SPEC_COMPILE_HINT).into()
}

/// Loads a JSON or TOML song spec file into a JSON object map.
pub fn load_song_spec(path: &str) -> Result<Map<String, Value>, Stop> {
    let display_path = pystr::path_str(path);
    let bytes = fs::read(path).map_err(|_| {
        AppError::invalid_argument(
            format!("song spec could not be read: {display_path}"),
            SPEC_LOAD_HINT,
        )
    })?;
    let invalid = |cause: String| {
        AppError::invalid_argument(
            format!("invalid song spec {display_path}: {cause}"),
            SPEC_LOAD_HINT,
        )
    };
    let raw = String::from_utf8(bytes).map_err(|_| invalid("not UTF-8 text".to_string()))?;

    if posix_suffix(path).eq_ignore_ascii_case(".toml") {
        let table: toml::Table =
            toml::from_str(&raw).map_err(|err| invalid(err.message().to_string()))?;
        toml_table_to_json_map(table)
    } else {
        let value: Value = serde_json::from_str(&raw).map_err(|err| {
            invalid(format!(
                "{}: line {} column {}",
                py_json_decode_msg(&raw, &err),
                err.line(),
                err.column()
            ))
        })?;
        match value {
            Value::Object(map) => Ok(map),
            _ => Err(AppError::invalid_argument(
                "song spec must decode to an object",
                SPEC_LOAD_HINT,
            )
            .into()),
        }
    }
}

/// Compiles a declarative song spec against live `song_info`, `tracks`, and `scenes` payloads.
/// Reads a clip slot's length and notes for the idempotency check.
pub type ClipNotesReader<'a> = dyn FnMut(i64, i64) -> Result<Option<Map<String, Value>>, Stop> + 'a;

/// Session facts the compiler needs to keep `song build` idempotent.
///
/// `clip_notes` is only called for slots listed in `occupied`. It returns a map
/// with `length` and `notes`; `None` means the slot holds a clip whose notes
/// cannot be read (for example audio).
#[derive(Default)]
pub struct SessionState<'a> {
    pub scale: Option<&'a Map<String, Value>>,
    pub occupied: Option<&'a HashMap<i64, Vec<i64>>>,
    pub clip_notes: Option<&'a mut ClipNotesReader<'a>>,
}

const NOTE_TOLERANCE: f64 = 1e-4;

fn note_f64(note: &Value, field: &str, default: f64) -> f64 {
    note.get(field).and_then(Value::as_f64).unwrap_or(default)
}

// Python's int() truncates floats, so `velocity = 90.0` compares as 90.
fn note_i64(note: &Value, field: &str, default: i64) -> i64 {
    note.get(field)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(default)
}

fn note_bool(note: &Value, field: &str, default: bool) -> bool {
    note.get(field).map(py_truthy).unwrap_or(default)
}

fn notes_match(compiled: &[Value], existing: &[Value]) -> bool {
    if compiled.len() != existing.len() {
        return false;
    }
    let sort_key = |note: &Value| {
        (
            note_f64(note, "start_time", 0.0),
            note_i64(note, "pitch", 0),
        )
    };
    let mut left: Vec<&Value> = compiled.iter().collect();
    let mut right: Vec<&Value> = existing.iter().collect();
    left.sort_by(|a, b| {
        sort_key(a)
            .partial_cmp(&sort_key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    right.sort_by(|a, b| {
        sort_key(a)
            .partial_cmp(&sort_key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (expected, actual) in left.iter().zip(right.iter()) {
        if note_i64(expected, "pitch", 0) != note_i64(actual, "pitch", 0)
            || note_i64(expected, "velocity", 100) != note_i64(actual, "velocity", 100)
            || note_bool(expected, "mute", false) != note_bool(actual, "mute", false)
            || note_i64(expected, "release_velocity", 64)
                != note_i64(actual, "release_velocity", 64)
        {
            return false;
        }
        for (field, default) in [
            ("start_time", 0.0),
            ("duration", 0.0),
            ("probability", 1.0),
            ("velocity_deviation", 0.0),
        ] {
            if (note_f64(expected, field, default) - note_f64(actual, field, default)).abs()
                > NOTE_TOLERANCE
            {
                return false;
            }
        }
    }
    true
}

fn validate_notes_within_length(
    target_key: &str,
    notes: &[Value],
    length: f64,
) -> Result<(), Stop> {
    for (index, note) in notes.iter().enumerate() {
        if note.get("start_time").is_none() {
            return Err(song_build_err(format!(
                "clip {} notes[{index}] missing start_time",
                pystr::repr_str(target_key)
            )));
        }
        let start = note_f64(note, "start_time", 0.0);
        if start < 0.0 || start >= length {
            return Err(song_build_err(format!(
                "clip {} has a note at beat {} outside its length {}",
                pystr::repr_str(target_key),
                pystr::format_py_float(start),
                pystr::format_py_float(length),
            )));
        }
    }
    Ok(())
}

fn scale_matches(current: Option<&Map<String, Value>>, target: &Map<String, Value>) -> bool {
    let Some(current) = current else {
        return false;
    };
    if current.get("root_note") != target.get("root_note") {
        return false;
    }
    for field in ["scale_name", "scale_mode"] {
        let Some(expected) = target.get(field) else {
            continue;
        };
        if expected.is_null() {
            continue;
        }
        if current.get(field) != Some(expected) {
            return false;
        }
    }
    true
}

pub fn compile_song_build_plan(
    spec: &Map<String, Value>,
    song_info: &Map<String, Value>,
    tracks_payload: &Map<String, Value>,
    scenes_payload: &Map<String, Value>,
    session: &mut SessionState<'_>,
) -> Result<Map<String, Value>, Stop> {
    let mut steps: Vec<Value> = Vec::new();
    let mut changes: Vec<Value> = Vec::new();

    plan_tempo(spec, song_info, &mut steps, &mut changes)?;
    plan_key(spec, session.scale, &mut steps, &mut changes)?;

    let existing_tracks = extract_object_list(tracks_payload.get("tracks"))?;
    let existing_scenes = extract_object_list(scenes_payload.get("scenes"))?;

    let spec_tracks = extract_object_list(spec.get("tracks"))?;
    let track_indices = plan_tracks(&spec_tracks, &existing_tracks, &mut steps, &mut changes)?;

    let spec_scenes = extract_value_list(spec.get("scenes"))?;
    let planned_scenes = plan_scenes(&spec_scenes, &existing_scenes, &mut steps, &mut changes)?;

    let mut scene_indices: HashMap<String, i64> = HashMap::new();
    for (idx, scene) in existing_scenes.iter().enumerate() {
        let name = scene.get("name").map(py_str).unwrap_or_default();
        scene_indices.insert(name, idx as i64);
    }
    for (name, idx) in planned_scenes {
        scene_indices.insert(name, idx);
    }

    match spec.get("clips") {
        None => {}
        Some(raw) if !py_truthy(raw) => {}
        Some(Value::Object(clips_spec)) => {
            plan_clips(
                clips_spec,
                &track_indices,
                &scene_indices,
                &mut steps,
                &mut changes,
                session,
            )?;
        }
        Some(_) => {
            return Err(song_build_err(
                "clips must be a mapping of Track/Scene -> clip spec",
            ));
        }
    }

    let in_sync = steps.is_empty();
    let mut out = Map::new();
    out.insert("in_sync".to_string(), json!(in_sync));
    out.insert("step_count".to_string(), json!(steps.len()));
    out.insert("changes".to_string(), Value::Array(changes));
    out.insert("steps".to_string(), Value::Array(steps));
    Ok(out)
}

fn posix_suffix(path_str: &str) -> &str {
    let trimmed = path_str.trim_end_matches('/');
    let file_name = trimmed.rsplit('/').next().unwrap_or(trimmed);
    if file_name.is_empty() || file_name == "." || file_name == ".." {
        return "";
    }
    let stripped = file_name.trim_start_matches('.');
    match stripped.rfind('.') {
        Some(dot) => &stripped[dot..],
        None => "",
    }
}

fn toml_value_to_json(value: toml::Value) -> Result<Value, Stop> {
    match value {
        toml::Value::String(s) => Ok(Value::String(s)),
        toml::Value::Integer(i) => Ok(Value::Number(i.into())),
        toml::Value::Float(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .ok_or(Stop::Fallback),
        toml::Value::Boolean(b) => Ok(Value::Bool(b)),
        toml::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(toml_value_to_json(item)?);
            }
            Ok(Value::Array(out))
        }
        toml::Value::Table(tbl) => Ok(Value::Object(toml_table_to_json_map(tbl)?)),
        toml::Value::Datetime(_) => Err(Stop::Fallback),
    }
}

fn toml_table_to_json_map(table: toml::Table) -> Result<Map<String, Value>, Stop> {
    let mut map = Map::with_capacity(table.len());
    for (k, v) in table {
        map.insert(k, toml_value_to_json(v)?);
    }
    Ok(map)
}

fn extract_object_list(raw: Option<&Value>) -> Result<Vec<Map<String, Value>>, Stop> {
    match raw {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(obj) = item.as_object() else {
                    return Err(Stop::Fallback);
                };
                out.push(obj.clone());
            }
            Ok(out)
        }
        Some(_) => Err(Stop::Fallback),
    }
}

fn extract_value_list(raw: Option<&Value>) -> Result<Vec<Value>, Stop> {
    match raw {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.clone()),
        Some(_) => Err(Stop::Fallback),
    }
}

fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                pystr::format_py_float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn as_f64_or_fallback(value: &Value) -> Result<f64, Stop> {
    match value {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()).ok_or(Stop::Fallback),
        _ => Err(Stop::Fallback),
    }
}

fn as_i64_or_fallback(value: &Value) -> Result<i64, Stop> {
    match value {
        Value::Number(n) => n.as_i64().ok_or(Stop::Fallback),
        _ => Err(Stop::Fallback),
    }
}

fn plan_tempo(
    spec: &Map<String, Value>,
    song_info: &Map<String, Value>,
    steps: &mut Vec<Value>,
    changes: &mut Vec<Value>,
) -> Result<(), Stop> {
    let Some(raw) = spec.get("tempo").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let target_tempo = as_f64_or_fallback(raw)?;
    let current_tempo = match song_info.get("tempo") {
        None | Some(Value::Null) => 0.0,
        Some(v) => as_f64_or_fallback(v)?,
    };
    if (current_tempo - target_tempo).abs() > 1e-6 {
        steps.push(json!({
            "name": "set_tempo",
            "args": { "tempo": target_tempo },
            "label": "set tempo",
        }));
        changes.push(json!({
            "kind": "tempo",
            "from": current_tempo,
            "to": target_tempo,
        }));
    }
    Ok(())
}

fn plan_key(
    spec: &Map<String, Value>,
    current_scale: Option<&Map<String, Value>>,
    steps: &mut Vec<Value>,
    changes: &mut Vec<Value>,
) -> Result<(), Stop> {
    let Some(key_spec) = spec.get("key").and_then(Value::as_object) else {
        return Ok(());
    };
    let root_raw = match key_spec.get("root") {
        None => "C".to_string(),
        Some(v) => py_str(v),
    };
    let Ok(root_num) = music_theory::root_pitch_class(&root_raw) else {
        return Err(song_build_err(format!(
            "invalid song key root: {}",
            pystr::repr_str(&root_raw)
        )));
    };
    let scale_name = key_spec.get("name").cloned().unwrap_or(Value::Null);
    let scale_mode = key_spec.get("mode").cloned().unwrap_or(Value::Null);
    let mut target = Map::new();
    target.insert("root_note".to_string(), json!(root_num));
    target.insert("scale_name".to_string(), scale_name);
    target.insert("scale_mode".to_string(), scale_mode);
    if scale_matches(current_scale, &target) {
        return Ok(());
    }
    steps.push(json!({
        "name": "song_scale_set",
        "args": target,
        "label": "set song scale",
    }));
    changes.push(json!({
        "kind": "key",
        "key": Value::Object(key_spec.clone()),
    }));
    Ok(())
}

fn append_instrument_step(
    entry: &Map<String, Value>,
    idx: i64,
    name: &str,
    has_existing_devices: bool,
    steps: &mut Vec<Value>,
    changes: &mut Vec<Value>,
) {
    let Some(instrument) = entry.get("instrument").filter(|v| py_truthy(v)) else {
        return;
    };
    if has_existing_devices {
        return;
    }
    let target = py_str(instrument);
    let (uri, path) = if target.contains(':') {
        (Some(target.as_str()), None)
    } else {
        (None, Some(target.as_str()))
    };
    steps.push(json!({
        "name": "load_instrument_or_effect",
        "args": {
            "track": idx,
            "uri": uri,
            "path": path,
            "target_track_mode": "existing",
        },
        "label": format!("load instrument on {name}"),
    }));
    changes.push(json!({
        "kind": "instrument_load",
        "track": name,
        "target": target,
    }));
}

fn plan_tracks(
    spec_tracks: &[Map<String, Value>],
    existing_tracks: &[Map<String, Value>],
    steps: &mut Vec<Value>,
    changes: &mut Vec<Value>,
) -> Result<HashMap<String, i64>, Stop> {
    let mut by_name: HashMap<String, &Map<String, Value>> = HashMap::new();
    let mut track_indices: HashMap<String, i64> = HashMap::new();
    let mut duplicates: Vec<String> = Vec::new();
    for tr in existing_tracks {
        let name = py_str(tr.get("name").ok_or(Stop::Fallback)?);
        let index = as_i64_or_fallback(tr.get("index").ok_or(Stop::Fallback)?)?;
        if by_name.insert(name.clone(), tr).is_some() {
            duplicates.push(name.clone());
        }
        track_indices.insert(name, index);
    }

    let mut next_index = existing_tracks.len() as i64;
    for entry in spec_tracks {
        let raw_name = entry.get("name").map(py_str).unwrap_or_default();
        let name = pystr::strip(&raw_name);
        if duplicates.iter().any(|dup| dup == name) {
            return Err(song_build_err(format!(
                "track {} matches more than one existing track; rename the duplicates",
                pystr::repr_str(name)
            )));
        }
        if name.is_empty() {
            return Err(song_build_err(
                "each track entry must have a non-empty name",
            ));
        }
        let kind = entry
            .get("type")
            .map(py_str)
            .unwrap_or_else(|| "midi".to_string())
            .to_lowercase();
        if kind != "midi" && kind != "audio" {
            return Err(song_build_err(format!(
                "track {} type must be midi or audio, got {}",
                pystr::repr_str(name),
                pystr::repr_str(&kind),
            )));
        }

        let (idx, has_existing_devices) = if let Some(existing) = by_name.get(name) {
            let idx = as_i64_or_fallback(existing.get("index").ok_or(Stop::Fallback)?)?;
            let has_devices = existing.get("devices").is_some_and(py_truthy);
            (idx, has_devices)
        } else {
            let idx = next_index;
            next_index += 1;
            let cmd = if kind == "midi" {
                "create_midi_track"
            } else {
                "create_audio_track"
            };
            steps.push(json!({
                "name": cmd,
                "args": { "index": idx },
                "label": format!("create track {name}"),
            }));
            steps.push(json!({
                "name": "set_track_name",
                "args": { "track_ref": { "mode": "index", "index": idx }, "name": name },
                "label": format!("name track {name}"),
            }));
            changes.push(json!({
                "kind": "track_create",
                "name": name,
                "type": kind,
                "index": idx,
            }));
            (idx, false)
        };

        append_instrument_step(entry, idx, name, has_existing_devices, steps, changes);
        track_indices.insert(name.to_string(), idx);
    }

    Ok(track_indices)
}

fn plan_scenes(
    spec_scenes: &[Value],
    existing_scenes: &[Map<String, Value>],
    steps: &mut Vec<Value>,
    changes: &mut Vec<Value>,
) -> Result<HashMap<String, i64>, Stop> {
    let mut scene_indices = HashMap::new();
    for (idx, raw_name) in spec_scenes.iter().enumerate() {
        let rendered = py_str(raw_name);
        let name = pystr::strip(&rendered);
        if name.is_empty() {
            return Err(song_build_err("scene names must not be empty"));
        }
        if idx >= existing_scenes.len() {
            steps.push(json!({
                "name": "create_scene",
                "args": { "index": idx },
                "label": format!("create scene {name}"),
            }));
            steps.push(json!({
                "name": "set_scene_name",
                "args": { "scene": idx, "name": name },
                "label": format!("name scene {name}"),
            }));
            changes.push(json!({
                "kind": "scene_create",
                "name": name,
                "index": idx,
            }));
        } else {
            let existing_name = existing_scenes[idx]
                .get("name")
                .map(py_str)
                .unwrap_or_default();
            if existing_name != name {
                steps.push(json!({
                    "name": "set_scene_name",
                    "args": { "scene": idx, "name": name },
                    "label": format!("rename scene {idx}"),
                }));
                changes.push(json!({
                    "kind": "scene_rename",
                    "name": name,
                    "index": idx,
                }));
            }
        }
        scene_indices.insert(name.to_string(), idx as i64);
    }
    Ok(scene_indices)
}

fn plan_clips(
    clips_spec: &Map<String, Value>,
    track_indices: &HashMap<String, i64>,
    scene_indices: &HashMap<String, i64>,
    steps: &mut Vec<Value>,
    changes: &mut Vec<Value>,
    session: &mut SessionState<'_>,
) -> Result<(), Stop> {
    for (target_key, raw_clip) in clips_spec {
        let Some(clip_spec) = raw_clip.as_object() else {
            return Err(Stop::Fallback);
        };
        let Some((track_name, scene_name)) = target_key.split_once('/') else {
            return Err(song_build_err(format!(
                "clip target must be Track/Scene, got {}",
                pystr::repr_str(target_key)
            )));
        };
        let Some(&t_idx) = track_indices.get(track_name) else {
            return Err(song_build_err(format!(
                "unknown track in clips: {}",
                pystr::repr_str(track_name)
            )));
        };
        let Some(&s_idx) = scene_indices.get(scene_name) else {
            return Err(song_build_err(format!(
                "unknown scene in clips: {}",
                pystr::repr_str(scene_name)
            )));
        };

        let length = match clip_spec.get("length") {
            None => 4.0,
            Some(v) => as_f64_or_fallback(v)?,
        };
        let has_notes = NOTE_SOURCES
            .iter()
            .any(|source| clip_spec.contains_key(*source));
        let notes = compile_clip_notes(target_key, clip_spec)?;
        validate_notes_within_length(target_key, &notes, length)?;
        let note_count = notes.len();

        let occupied = session
            .occupied
            .and_then(|occupied| occupied.get(&t_idx))
            .is_some_and(|clips| clips.contains(&s_idx));
        if occupied {
            let Some(reader) = session.clip_notes.as_mut() else {
                return Err(song_build_err(format!(
                    "clip {} already exists; pass clip notes to reconcile it",
                    pystr::repr_str(target_key)
                )));
            };
            let existing = reader(t_idx, s_idx)?;
            let Some(existing) = existing else {
                return Err(song_build_err(format!(
                    "clip {} is occupied by a non-MIDI clip; clear the slot first",
                    pystr::repr_str(target_key)
                )));
            };
            let existing_length = existing
                .get("length")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let existing_loop_start = existing
                .get("loop_start")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let existing_notes = existing
                .get("notes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let resize = (existing_length - length).abs() > NOTE_TOLERANCE;
            // Live plays only the loop, so notes written from beat 0 need the loop to start there.
            let loop_moved = has_notes && existing_loop_start.abs() > NOTE_TOLERANCE;
            let rewrite = has_notes && (resize || !notes_match(&notes, &existing_notes));
            if !(resize || loop_moved || rewrite) {
                continue;
            }
            if resize || loop_moved {
                steps.push(json!({
                    "name": "clip_loop_set",
                    "args": {
                        "track": t_idx,
                        "clip": s_idx,
                        "start": 0.0,
                        "end": length,
                        "enabled": true,
                    },
                    "label": format!("resize clip {target_key}"),
                }));
            }
            if rewrite {
                steps.push(json!({
                    "name": "replace_clip_notes",
                    "args": { "track": t_idx, "clip": s_idx, "notes": notes },
                    "label": format!("repopulate clip {target_key}"),
                }));
            }
            changes.push(json!({
                "kind": "clip",
                "target": target_key,
                "note_count": note_count,
            }));
            continue;
        }

        steps.push(json!({
            "name": "create_clip",
            "args": { "track": t_idx, "clip": s_idx, "length": length },
            "label": format!("create clip {target_key}"),
        }));
        if !notes.is_empty() {
            steps.push(json!({
                "name": "replace_clip_notes",
                "args": { "track": t_idx, "clip": s_idx, "notes": notes },
                "label": format!("populate clip {target_key}"),
            }));
        }
        changes.push(json!({
            "kind": "clip",
            "target": target_key,
            "note_count": note_count,
        }));
    }
    Ok(())
}

const NOTE_SOURCES: [&str; 3] = ["notes", "pattern", "progression"];

/// 32-bit FNV-1a of the clip key, matching `_clip_seed` in Python, so chance
/// patterns compile the same on every run.
fn clip_seed(target_key: &str) -> i64 {
    let mut value: u32 = 0x811C_9DC5;
    for byte in target_key.bytes() {
        value = (value ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    i64::from(value)
}

fn compile_clip_notes(
    target_key: &str,
    clip_spec: &Map<String, Value>,
) -> Result<Vec<Value>, Stop> {
    if let Some(raw_notes) = clip_spec.get("notes") {
        let Some(items) = raw_notes.as_array() else {
            return Err(Stop::Fallback);
        };
        // The remote requires mute on every note; the spec may leave it out like notes_match does.
        return Ok(items
            .iter()
            .map(|note| match note {
                Value::Object(fields) => {
                    let mut fields = fields.clone();
                    let mute = fields.get("mute").is_some_and(py_truthy);
                    fields.insert("mute".to_string(), Value::Bool(mute));
                    Value::Object(fields)
                }
                other => other.clone(),
            })
            .collect());
    }
    let length = match clip_spec.get("length") {
        None => 4.0,
        Some(v) => as_f64_or_fallback(v)?,
    };
    if let Some(pattern_val) = clip_spec.get("pattern") {
        let pattern_text = py_str(pattern_val);
        let default_velocity = match clip_spec.get("velocity") {
            None => 100,
            Some(v) => as_i64_or_fallback(v)?,
        };
        let gate = match clip_spec.get("gate") {
            None => 1.0,
            Some(v) => as_f64_or_fallback(v)?,
        };
        let cycles = match clip_spec.get("cycles") {
            None => 1,
            Some(v) => as_i64_or_fallback(v)?,
        };
        let node = parse_pattern(&pattern_text)
            .map_err(|err| song_build_err(format!("invalid clip pattern: {}", err.message)))?;
        let notes = compile_pattern(
            &node,
            length,
            default_velocity,
            gate,
            cycles,
            clip_seed(target_key),
        )
        .map_err(|err| song_build_err(format!("invalid clip pattern: {err}")))?;
        return Ok(notes.into_iter().map(Value::Object).collect());
    }
    if let Some(prog_val) = clip_spec.get("progression") {
        let prog_text = py_str(prog_val);
        // Python parses only string keys; other values never reach `parse_key`.
        let key_opt = match clip_spec.get("key") {
            Some(Value::String(text)) => {
                Some(harmony::parse_key(text).map_err(map_progression_err)?)
            }
            _ => None,
        };
        let chords = harmony::parse_progression(&prog_text, key_opt.as_ref())
            .map_err(map_progression_err)?;
        let bars_per_chord = match clip_spec.get("bars_per_chord") {
            None => 1.0,
            Some(v) => as_f64_or_fallback(v)?,
        };
        let voicing = clip_spec
            .get("voicing")
            .map(py_str)
            .unwrap_or_else(|| "close".to_string());
        let rhythm = match clip_spec.get("rhythm") {
            None | Some(Value::Null) => None,
            Some(v) => Some(py_str(v)),
        };
        let notes = harmony::progression_notes_with_rhythm(
            &chords,
            bars_per_chord * 4.0,
            60,
            &voicing,
            true,
            rhythm.as_deref(),
        )
        .map_err(map_progression_err)?;
        return Ok(notes.into_iter().map(Value::Object).collect());
    }
    Ok(Vec::new())
}

fn map_progression_err(err: HarmonyFailure) -> Stop {
    match err {
        HarmonyFailure::Error(msg) => song_build_err(format!("invalid clip progression: {msg}")),
        HarmonyFailure::Fallback => Stop::Fallback,
    }
}

// ---------------------------------------------------------------------------
// Mini-notation pattern compiler (`src/ableton_cli/pattern_notation.py`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PatternSyntaxError {
    message: String,
    #[allow(dead_code)]
    column: usize,
}

#[derive(Clone, Debug)]
enum PatternNode {
    Rest,
    NoteEvent {
        pitch: i64,
        velocity: Option<i64>,
    },
    Chord(Vec<PatternNode>),
    Repeat {
        node: Box<PatternNode>,
        count: usize,
    },
    Sequence(Vec<PatternNode>),
    Alternation(Vec<PatternNode>),
    Euclidean {
        node: Box<PatternNode>,
        pulses: usize,
        steps: usize,
        rotation: isize,
    },
    Chance {
        node: Box<PatternNode>,
        probability: f64,
    },
}

struct PatternParser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl PatternParser {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            pos: 0,
            depth: 0,
        }
    }

    fn err(&self, message: impl Into<String>, column: usize) -> PatternSyntaxError {
        PatternSyntaxError {
            message: message.into(),
            column,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() || ('\x1c'..='\x1f').contains(&c) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse(&mut self) -> Result<PatternNode, PatternSyntaxError> {
        self.skip_ws();
        let mut steps = Vec::new();
        while self.pos < self.chars.len() {
            steps.push(self.parse_step()?);
            self.skip_ws();
        }
        if steps.is_empty() {
            return Err(self.err("pattern must contain at least one step", 1));
        }
        Ok(PatternNode::Sequence(steps))
    }

    fn parse_step(&mut self) -> Result<PatternNode, PatternSyntaxError> {
        let mut node = self.parse_element()?;
        while let Some(ch) = self.peek() {
            if !matches!(ch, '*' | '(' | '?') {
                break;
            }
            node = self.parse_suffix(node, ch)?;
        }
        Ok(node)
    }

    fn parse_suffix(
        &mut self,
        node: PatternNode,
        ch: char,
    ) -> Result<PatternNode, PatternSyntaxError> {
        match ch {
            '*' => self.parse_repeat_suffix(node),
            '(' => self.parse_euclidean_suffix(node),
            _ => self.parse_chance_suffix(node),
        }
    }

    fn parse_repeat_suffix(
        &mut self,
        node: PatternNode,
    ) -> Result<PatternNode, PatternSyntaxError> {
        self.pos += 1;
        let column = self.pos + 1;
        let count = self.parse_int()?;
        if count < 1 {
            return Err(self.err(format!("repeat count must be >= 1, got {count}"), column));
        }
        // The original would run out of memory; `song build` cannot fall back to it.
        if count > MAX_NATIVE_REPEAT {
            return Err(self.err(
                format!("repeat count must be <= {MAX_NATIVE_REPEAT}, got {count}"),
                column,
            ));
        }
        Ok(PatternNode::Repeat {
            node: Box::new(node),
            count: count as usize,
        })
    }

    fn parse_euclidean_suffix(
        &mut self,
        node: PatternNode,
    ) -> Result<PatternNode, PatternSyntaxError> {
        let column = self.pos + 1;
        self.pos += 1;
        self.skip_ws();
        let pulses = self.parse_int()?;
        self.consume_comma(column)?;
        let steps = self.parse_int()?;
        let mut rotation: i64 = 0;
        self.skip_ws();
        if self.peek() == Some(',') {
            self.pos += 1;
            self.skip_ws();
            rotation = self.parse_int()?;
            self.skip_ws();
        }
        if self.peek() != Some(')') {
            return Err(self.err("expected ')' in euclidean modifier", self.pos + 1));
        }
        self.pos += 1;
        if steps < 1 {
            return Err(self.err(format!("euclidean steps must be >= 1, got {steps}"), column));
        }
        if !(0..=steps).contains(&pulses) {
            return Err(self.err(
                format!("euclidean pulses must be in [0, {steps}], got {pulses}"),
                column,
            ));
        }
        Ok(PatternNode::Euclidean {
            node: Box::new(node),
            pulses: pulses as usize,
            steps: steps as usize,
            rotation: rotation as isize,
        })
    }

    fn consume_comma(&mut self, column: usize) -> Result<(), PatternSyntaxError> {
        self.skip_ws();
        if self.peek() != Some(',') {
            return Err(self.err("expected ',' in euclidean modifier", column));
        }
        self.pos += 1;
        self.skip_ws();
        Ok(())
    }

    fn parse_chance_suffix(
        &mut self,
        node: PatternNode,
    ) -> Result<PatternNode, PatternSyntaxError> {
        self.pos += 1;
        let column = self.pos + 1;
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Ok(PatternNode::Chance {
                node: Box::new(node),
                probability: 0.5,
            });
        }
        let slice: String = self.chars[start..self.pos].iter().collect();
        let probability: f64 = slice
            .parse()
            .map_err(|_| self.err("invalid probability value", column))?;
        if !(0.0..=1.0).contains(&probability) {
            return Err(self.err(
                format!(
                    "probability must be in [0.0, 1.0], got {}",
                    pystr::format_py_float(probability)
                ),
                column,
            ));
        }
        Ok(PatternNode::Chance {
            node: Box::new(node),
            probability,
        })
    }

    fn parse_element(&mut self) -> Result<PatternNode, PatternSyntaxError> {
        let column = self.pos + 1;
        let Some(ch) = self.peek() else {
            return Err(self.err("unexpected end of pattern", column));
        };
        match ch {
            '~' => {
                self.pos += 1;
                Ok(PatternNode::Rest)
            }
            '[' => Ok(PatternNode::Sequence(
                self.parse_delimited(']', column, "group")?,
            )),
            '<' => Ok(PatternNode::Alternation(self.parse_delimited(
                '>',
                column,
                "alternation",
            )?)),
            _ => self.parse_chord(),
        }
    }

    fn parse_delimited(
        &mut self,
        closing: char,
        column: usize,
        label: &str,
    ) -> Result<Vec<PatternNode>, PatternSyntaxError> {
        // The original would hit RecursionError; `song build` cannot fall back to it.
        if self.depth >= MAX_NATIVE_NESTING {
            return Err(self.err(
                format!("pattern nesting is deeper than {MAX_NATIVE_NESTING} levels"),
                column,
            ));
        }
        self.depth += 1;
        let opener = self.chars[self.pos];
        self.pos += 1;
        self.skip_ws();
        let mut steps = Vec::new();
        loop {
            if self.pos >= self.chars.len() {
                return Err(self.err(format!("unclosed '{opener}'"), column));
            }
            if self.chars[self.pos] == closing {
                self.pos += 1;
                break;
            }
            steps.push(self.parse_step()?);
            self.skip_ws();
        }
        if steps.is_empty() {
            return Err(self.err(format!("empty {label} '{opener}{closing}'"), column));
        }
        self.depth -= 1;
        Ok(steps)
    }

    fn parse_chord(&mut self) -> Result<PatternNode, PatternSyntaxError> {
        let mut notes = vec![self.parse_note()?];
        while self.peek() == Some(',') {
            self.pos += 1;
            notes.push(self.parse_note()?);
        }
        if notes.len() == 1 {
            Ok(notes.pop().unwrap())
        } else {
            Ok(PatternNode::Chord(notes))
        }
    }

    fn parse_note(&mut self) -> Result<PatternNode, PatternSyntaxError> {
        let pitch = self.parse_pitch()?;
        let mut velocity = None;
        if self.peek() == Some('@') {
            self.pos += 1;
            let column = self.pos + 1;
            let vel = self.parse_int()?;
            if !(0..=127).contains(&vel) {
                return Err(self.err(format!("velocity out of range: {vel}"), column));
            }
            velocity = Some(vel);
        }
        Ok(PatternNode::NoteEvent { pitch, velocity })
    }

    fn parse_pitch(&mut self) -> Result<i64, PatternSyntaxError> {
        let column = self.pos + 1;
        let Some(ch) = self.peek() else {
            return Err(self.err("expected a pitch", column));
        };
        if ch.is_ascii_digit() {
            let number = self.parse_int()?;
            if !(0..=127).contains(&number) {
                return Err(self.err(format!("MIDI pitch out of range: {number}"), column));
            }
            return Ok(number);
        }
        self.parse_note_name()
    }

    fn parse_note_name(&mut self) -> Result<i64, PatternSyntaxError> {
        let start = self.pos;
        let column = self.pos + 1;
        let base_pc = match self.peek().map(|c| c.to_ascii_lowercase()) {
            Some('c') => 0,
            Some('d') => 2,
            Some('e') => 4,
            Some('f') => 5,
            Some('g') => 7,
            Some('a') => 9,
            Some('b') => 11,
            _ => return Err(self.err(format!("invalid pitch at column {column}"), column)),
        };
        let mut pitch_class = base_pc;
        self.pos += 1;
        if let Some(acc @ ('#' | 'b')) = self.peek() {
            pitch_class += if acc == '#' { 1 } else { -1 };
            self.pos += 1;
        }
        let octave_start = self.pos;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == octave_start {
            return Err(self.err(format!("missing octave at column {column}"), column));
        }
        let oct_slice: String = self.chars[octave_start..self.pos].iter().collect();
        if oct_slice == "-" {
            return Err(self.err(format!("missing octave at column {column}"), column));
        }
        // A failed parse here is an octave beyond i64, which is out of MIDI range too.
        let midi = oct_slice
            .parse::<i64>()
            .ok()
            .and_then(|octave| octave.checked_add(OCTAVE_OFFSET))
            .and_then(|shifted| shifted.checked_mul(12))
            .and_then(|base| base.checked_add(pitch_class))
            .filter(|midi| (0..=127).contains(midi));
        let Some(midi) = midi else {
            let token: String = self.chars[start..self.pos].iter().collect();
            return Err(self.err(
                format!("pitch out of MIDI range: {}", pystr::repr_str(&token)),
                column,
            ));
        };
        Ok(midi)
    }

    fn parse_int(&mut self) -> Result<i64, PatternSyntaxError> {
        let start = self.pos;
        let column = self.pos + 1;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == digits_start {
            return Err(self.err(format!("expected an integer at column {column}"), column));
        }
        let slice: String = self.chars[start..self.pos].iter().collect();
        slice
            .parse()
            .map_err(|_| self.err(format!("expected an integer at column {column}"), column))
    }
}

fn parse_pattern(pattern: &str) -> Result<PatternNode, PatternSyntaxError> {
    PatternParser::new(pattern).parse()
}

fn compile_pattern(
    node: &PatternNode,
    pattern_length: f64,
    default_velocity: i64,
    gate: f64,
    cycles: i64,
    rng_seed: i64,
) -> Result<Vec<Map<String, Value>>, String> {
    if pattern_length <= 0.0 {
        return Err("pattern_length must be > 0".to_string());
    }
    if !(0.0 < gate && gate <= 1.0) {
        return Err("gate must be in (0.0, 1.0]".to_string());
    }
    if cycles < 1 {
        return Err("cycles must be >= 1".to_string());
    }
    let mut rng = PyRandom::seed_i64(rng_seed);
    let cycle_length = pattern_length / (cycles as f64);
    let mut events = Vec::new();
    for cycle_index in 0..(cycles as usize) {
        compile_node(
            node,
            (cycle_index as f64) * cycle_length,
            cycle_length,
            default_velocity,
            gate,
            cycle_index,
            &mut rng,
            &mut events,
        );
    }
    events.sort_by(|a, b| {
        let sa = a.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        let sb = b.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        let pa = a.get("pitch").and_then(Value::as_i64).unwrap_or(0);
        let pb = b.get("pitch").and_then(Value::as_i64).unwrap_or(0);
        sa.total_cmp(&sb).then_with(|| pa.cmp(&pb))
    });
    Ok(events)
}

#[allow(clippy::too_many_arguments)]
fn compile_node(
    node: &PatternNode,
    start: f64,
    length: f64,
    default_velocity: i64,
    gate: f64,
    cycle_index: usize,
    rng: &mut PyRandom,
    out: &mut Vec<Map<String, Value>>,
) {
    match node {
        PatternNode::Rest => {}
        PatternNode::NoteEvent { pitch, velocity } => {
            let mut note = Map::new();
            note.insert("pitch".to_string(), json!(pitch));
            note.insert("start_time".to_string(), json!(round6(start)));
            note.insert("duration".to_string(), json!(round6(length * gate)));
            note.insert(
                "velocity".to_string(),
                json!(velocity.unwrap_or(default_velocity)),
            );
            note.insert("mute".to_string(), json!(false));
            out.push(note);
        }
        PatternNode::Chord(notes) => {
            for item in notes {
                compile_node(
                    item,
                    start,
                    length,
                    default_velocity,
                    gate,
                    cycle_index,
                    rng,
                    out,
                );
            }
        }
        PatternNode::Repeat { node: inner, count } => {
            let step_len = length / (*count as f64);
            for idx in 0..*count {
                compile_node(
                    inner,
                    start + (idx as f64) * step_len,
                    step_len,
                    default_velocity,
                    gate,
                    cycle_index,
                    rng,
                    out,
                );
            }
        }
        PatternNode::Sequence(steps) => {
            let step_len = length / (steps.len() as f64);
            for (idx, step) in steps.iter().enumerate() {
                compile_node(
                    step,
                    start + (idx as f64) * step_len,
                    step_len,
                    default_velocity,
                    gate,
                    cycle_index,
                    rng,
                    out,
                );
            }
        }
        PatternNode::Alternation(steps) => {
            let chosen = &steps[cycle_index % steps.len()];
            compile_node(
                chosen,
                start,
                length,
                default_velocity,
                gate,
                cycle_index,
                rng,
                out,
            );
        }
        PatternNode::Euclidean {
            node: inner,
            pulses,
            steps,
            rotation,
        } => {
            let hits = rotate_pattern(&bjorklund(*steps, *pulses).unwrap_or_default(), *rotation);
            let step_len = length / (*steps as f64);
            for (idx, hit) in hits.into_iter().enumerate() {
                if hit {
                    compile_node(
                        inner,
                        start + (idx as f64) * step_len,
                        step_len,
                        default_velocity,
                        gate,
                        cycle_index,
                        rng,
                        out,
                    );
                }
            }
        }
        PatternNode::Chance {
            node: inner,
            probability,
        } => {
            if rng.random() >= *probability {
                return;
            }
            compile_node(
                inner,
                start,
                length,
                default_velocity,
                gate,
                cycle_index,
                rng,
                out,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output;

    #[test]
    fn extreme_patterns_fail_with_syntax_errors() {
        let nested = format!("{}c3{}", "[".repeat(5000), "]".repeat(5000));
        let message = |pattern: &str| parse_pattern(pattern).unwrap_err().message;
        assert_eq!(
            message(&nested),
            "pattern nesting is deeper than 100 levels"
        );
        assert_eq!(
            message("c3*100000000000"),
            "repeat count must be <= 65536, got 100000000000"
        );
        assert_eq!(
            message("c9223372036854775806"),
            "pitch out of MIDI range: 'c9223372036854775806'"
        );
        assert_eq!(message("c-"), "missing octave at column 1");
    }

    #[test]
    fn spec_notes_without_mute_get_mute_false() {
        let clip = output::object(json!({
            "length": 4.0,
            "notes": [{"pitch": 36, "start_time": 0.0, "duration": 0.5, "velocity": 100}],
        }));
        let notes = compile_clip_notes("Bass/Intro", &clip).ok().unwrap();
        assert_eq!(notes[0]["mute"], json!(false));
    }

    #[test]
    fn compile_plan_skips_matching_scale_and_clip_notes() {
        let spec = output::object(json!({
            "tempo": 120.0,
            "key": {"root": "F#", "name": "Minor", "mode": true},
            "tracks": [{"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": {"length": 4.0, "notes": [
                {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false},
                {"pitch": 38, "start_time": 2.0, "duration": 1.0, "velocity": 100, "mute": false}
            ]}},
        }));
        let song_info = output::object(json!({"tempo": 120.0}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));
        let scale = output::object(json!({
            "root_note": 6, "scale_name": "Minor", "scale_mode": true
        }));
        let mut occupied: HashMap<i64, Vec<i64>> = HashMap::new();
        occupied.insert(0, vec![0]);
        let mut reader = |_track: i64, _clip: i64| {
            Ok(Some(output::object(json!({
                "length": 4.0,
                "notes": [
                    {"note_id": 1, "pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false, "probability": 1.0, "velocity_deviation": 0.0, "release_velocity": 64},
                    {"note_id": 2, "pitch": 38, "start_time": 2.0, "duration": 1.0, "velocity": 100, "mute": false, "probability": 1.0, "velocity_deviation": 0.0, "release_velocity": 64},
                ],
            }))))
        };
        let mut session = SessionState {
            scale: Some(&scale),
            occupied: Some(&occupied),
            clip_notes: Some(&mut reader),
        };

        let plan = compile_song_build_plan(&spec, &song_info, &tracks, &scenes, &mut session)
            .ok()
            .unwrap();
        assert_eq!(plan["in_sync"], json!(true));
        assert_eq!(plan["steps"], json!([]));
    }

    #[test]
    fn compile_plan_repopulates_notes_when_the_slot_differs() {
        let spec = output::object(json!({
            "tracks": [{"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": {"length": 4.0, "notes": [
                {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false}
            ]}},
        }));
        let song_info = output::object(json!({"tempo": 120.0}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));
        let mut occupied: HashMap<i64, Vec<i64>> = HashMap::new();
        occupied.insert(0, vec![0]);
        let mut reader = |_track: i64, _clip: i64| {
            Ok(Some(output::object(json!({
                "length": 4.0,
                "notes": [
                    {"pitch": 40, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false},
                ],
            }))))
        };
        let mut session = SessionState {
            scale: None,
            occupied: Some(&occupied),
            clip_notes: Some(&mut reader),
        };

        let plan = compile_song_build_plan(&spec, &song_info, &tracks, &scenes, &mut session)
            .ok()
            .unwrap();
        let names: Vec<&str> = plan["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["replace_clip_notes"]);
        assert_eq!(
            plan["steps"][0]["label"],
            json!("repopulate clip Bass/Intro")
        );
    }

    #[test]
    fn compile_plan_resizes_an_existing_clip_with_a_different_length() {
        let spec = output::object(json!({
            "tracks": [{"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": {"length": 8.0, "notes": [
                {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false}
            ]}},
        }));
        let song_info = output::object(json!({"tempo": 120.0}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));
        let mut occupied: HashMap<i64, Vec<i64>> = HashMap::new();
        occupied.insert(0, vec![0]);
        let mut reader = |_track: i64, _clip: i64| {
            Ok(Some(output::object(json!({
                "length": 4.0,
                "notes": [
                    {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false},
                ],
            }))))
        };
        let mut session = SessionState {
            scale: None,
            occupied: Some(&occupied),
            clip_notes: Some(&mut reader),
        };

        let plan = compile_song_build_plan(&spec, &song_info, &tracks, &scenes, &mut session)
            .ok()
            .unwrap();
        let names: Vec<&str> = plan["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["clip_loop_set", "replace_clip_notes"]);
        assert_eq!(
            plan["steps"][0]["args"],
            json!({"track": 0, "clip": 0, "start": 0.0, "end": 8.0, "enabled": true})
        );
    }

    #[test]
    fn compile_plan_rejects_an_unreadable_clip_in_the_target_slot() {
        let spec = output::object(json!({
            "tracks": [{"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": {"length": 4.0, "notes": [
                {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false}
            ]}},
        }));
        let song_info = output::object(json!({"tempo": 120.0}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));
        let mut occupied: HashMap<i64, Vec<i64>> = HashMap::new();
        occupied.insert(0, vec![0]);
        let mut reader = |_track: i64, _clip: i64| Ok(None);
        let mut session = SessionState {
            scale: None,
            occupied: Some(&occupied),
            clip_notes: Some(&mut reader),
        };

        let err = compile_song_build_plan(&spec, &song_info, &tracks, &scenes, &mut session)
            .err()
            .unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.message.contains("non-MIDI clip")
        ));
    }

    #[test]
    fn compile_plan_rejects_notes_beyond_the_clip_length() {
        let spec = output::object(json!({
            "tracks": [{"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": {"length": 4.0, "notes": [
                {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": false},
                {"pitch": 36, "start_time": 8.0, "duration": 1.0, "velocity": 100, "mute": false}
            ]}},
        }));
        let song_info = output::object(json!({"tempo": 120.0}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));

        let err = compile_song_build_plan(
            &spec,
            &song_info,
            &tracks,
            &scenes,
            &mut SessionState::default(),
        )
        .err()
        .unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.message == "clip 'Bass/Intro' has a note at beat 8.0 outside its length 4.0"
        ));
    }

    #[test]
    fn compile_plan_is_idempotent_when_session_matches() {
        let spec = output::object(json!({
            "tempo": 124.0,
            "tracks": [{"name": "Drums", "type": "midi"}],
            "scenes": ["Intro", "Drop"],
        }));
        let song_info = output::object(json!({"tempo": 124.0}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Drums", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({
            "scenes": [{"index": 0, "name": "Intro"}, {"index": 1, "name": "Drop"}]
        }));

        let plan = compile_song_build_plan(
            &spec,
            &song_info,
            &tracks,
            &scenes,
            &mut SessionState::default(),
        )
        .ok()
        .unwrap();
        assert_eq!(plan["in_sync"], json!(true));
        assert_eq!(plan["steps"], json!([]));
    }

    #[test]
    fn compile_plan_emits_steps_for_tracks_scenes_and_pattern_clips() {
        let spec = output::object(json!({
            "tempo": 128.0,
            "tracks": [{"name": "Drums", "type": "midi"}, {"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {
                "Drums/Intro": {"length": 4.0, "pattern": "36 ~ 38 ~"},
            },
        }));
        let song_info = output::object(json!({"tempo": 120.0}));
        let tracks = output::object(json!({"tracks": []}));
        let scenes = output::object(json!({"scenes": []}));

        let plan = compile_song_build_plan(
            &spec,
            &song_info,
            &tracks,
            &scenes,
            &mut SessionState::default(),
        )
        .ok()
        .unwrap();
        assert_eq!(plan["in_sync"], json!(false));
        let names: Vec<&str> = plan["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "set_tempo",
                "create_midi_track",
                "set_track_name",
                "create_midi_track",
                "set_track_name",
                "create_scene",
                "set_scene_name",
                "create_clip",
                "replace_clip_notes",
            ]
        );
        let notes = plan["steps"][8]["args"]["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0]["pitch"], json!(36));
        assert_eq!(notes[0]["start_time"], json!(0.0));
        assert_eq!(notes[1]["pitch"], json!(38));
        assert_eq!(notes[1]["start_time"], json!(2.0));

        // set_track_name goes through the remote ref validator, so it needs a track_ref object.
        assert_eq!(
            plan["steps"][2]["args"],
            json!({"track_ref": {"mode": "index", "index": 0}, "name": "Drums"})
        );
    }

    #[test]
    fn pattern_and_progression_clip_compilers_match_python() {
        let node = parse_pattern("[c3,e3 g3]*2 <36 38>(3,8)").unwrap();
        let notes = compile_pattern(&node, 4.0, 100, 0.5, 2, 1).unwrap();
        assert!(!notes.is_empty());

        let spec = output::object(json!({
            "tracks": [{"name": "Pad", "type": "midi"}],
            "scenes": ["Verse"],
            "clips": {
                "Pad/Verse": {
                    "length": 8.0,
                    "progression": "i-VI",
                    "key": "F minor",
                    "bars_per_chord": 1.0,
                    "voicing": "close",
                    "rhythm": "x ~ x ~",
                }
            }
        }));
        let plan = compile_song_build_plan(
            &spec,
            &output::object(json!({"tempo": 120.0})),
            &output::object(json!({"tracks": []})),
            &output::object(json!({"scenes": []})),
            &mut SessionState::default(),
        )
        .ok()
        .unwrap();
        let clip_notes = plan["steps"][5]["args"]["notes"].as_array().unwrap();
        // 2 chords * 2 hits * 3 triad notes = 12 notes
        assert_eq!(clip_notes.len(), 12);
    }

    #[test]
    fn invalid_spec_errors_match_python() {
        let bad_target = output::object(json!({
            "tracks": [],
            "scenes": [],
            "clips": {"Drums": {}}
        }));
        let err = compile_song_build_plan(
            &bad_target,
            &Map::new(),
            &Map::new(),
            &Map::new(),
            &mut SessionState::default(),
        )
        .err()
        .unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.code == "INVALID_ARGUMENT" && e.message == "clip target must be Track/Scene, got 'Drums'"
        ));
    }

    #[test]
    fn malformed_spec_files_are_invalid_arguments() {
        let dir = std::env::temp_dir().join(format!("ableton-cli-spec-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (name, content, message) in [
            ("a.json", &b"{\"a\":"[..], "Expecting value: line 1"),
            ("b.toml", b"a = = 1", ""),
            ("c.json", b"\xff\xfe", "not UTF-8 text"),
        ] {
            let path = dir.join(name);
            fs::write(&path, content).unwrap();
            let path = path.to_string_lossy().into_owned();
            match load_song_spec(&path) {
                Err(Stop::Error(e)) => {
                    assert_eq!(e.code, "INVALID_ARGUMENT");
                    let prefix = format!("invalid song spec {path}: {message}");
                    assert!(e.message.starts_with(&prefix), "{}", e.message);
                }
                _ => panic!("expected INVALID_ARGUMENT for {name}"),
            }
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    fn occupied_plan(clip_spec: Value, existing: Value) -> Result<Map<String, Value>, Stop> {
        let spec = output::object(json!({
            "tracks": [{"name": "Bass", "type": "midi"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": clip_spec},
        }));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]
        }));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));
        let mut occupied: HashMap<i64, Vec<i64>> = HashMap::new();
        occupied.insert(0, vec![0]);
        let mut reader = |_track: i64, _clip: i64| Ok(Some(output::object(existing.clone())));
        let mut session = SessionState {
            scale: None,
            occupied: Some(&occupied),
            clip_notes: Some(&mut reader),
        };
        compile_song_build_plan(&spec, &Map::new(), &tracks, &scenes, &mut session)
    }

    fn step_names(plan: &Map<String, Value>) -> Vec<&str> {
        plan["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["name"].as_str().unwrap())
            .collect()
    }

    fn note(pitch: i64, start: f64) -> Value {
        json!({"pitch": pitch, "start_time": start, "duration": 1.0, "velocity": 100, "mute": false})
    }

    #[test]
    fn compile_plan_keeps_notes_when_the_spec_clip_defines_none() {
        let existing = json!({"length": 4.0, "notes": [note(36, 0.0)]});
        let plan = occupied_plan(json!({"length": 4.0}), existing.clone())
            .ok()
            .unwrap();
        assert_eq!(plan["in_sync"], json!(true));
        let resized = occupied_plan(json!({"length": 8.0}), existing)
            .ok()
            .unwrap();
        assert_eq!(step_names(&resized), vec!["clip_loop_set"]);
    }

    #[test]
    fn compile_plan_clears_notes_for_an_explicit_empty_list() {
        let existing = json!({"length": 4.0, "notes": [note(36, 0.0)]});
        let plan = occupied_plan(json!({"length": 4.0, "notes": []}), existing)
            .ok()
            .unwrap();
        assert_eq!(step_names(&plan), vec!["replace_clip_notes"]);
        assert_eq!(plan["steps"][0]["args"]["notes"], json!([]));
    }

    #[test]
    fn compile_plan_resets_a_loop_that_does_not_start_at_zero() {
        let existing = json!({"length": 4.0, "loop_start": 4.0, "notes": [note(36, 0.0)]});
        let plan = occupied_plan(json!({"length": 4.0, "notes": [note(36, 0.0)]}), existing)
            .ok()
            .unwrap();
        assert_eq!(plan["in_sync"], json!(false));
        assert_eq!(step_names(&plan), vec!["clip_loop_set"]);
        assert_eq!(plan["steps"][0]["args"]["start"], json!(0.0));
        assert_eq!(plan["steps"][0]["args"]["end"], json!(4.0));
    }

    #[test]
    fn compile_plan_matches_integral_float_note_fields() {
        let float_note =
            json!({"pitch": 36.0, "start_time": 0.0, "duration": 1.0, "velocity": 90.0, "mute": 0});
        let existing = json!({"length": 4.0, "notes": [
            {"pitch": 36, "start_time": 0.0, "duration": 1.0, "velocity": 90, "mute": false}
        ]});
        let plan = occupied_plan(json!({"length": 4.0, "notes": [float_note]}), existing)
            .ok()
            .unwrap();
        assert_eq!(plan["in_sync"], json!(true));
    }

    #[test]
    fn compile_plan_propagates_a_clip_read_error() {
        let spec = output::object(json!({
            "clips": {"Bass/Intro": {"length": 4.0, "notes": [note(36, 0.0)]}},
        }));
        let tracks = output::object(json!({"tracks": [{"index": 0, "name": "Bass"}]}));
        let scenes = output::object(json!({"scenes": [{"index": 0, "name": "Intro"}]}));
        let mut occupied: HashMap<i64, Vec<i64>> = HashMap::new();
        occupied.insert(0, vec![0]);
        let mut reader = |_track: i64, _clip: i64| -> Result<Option<Map<String, Value>>, Stop> {
            Err(AppError::invalid_argument("timed out", "retry").into())
        };
        let mut session = SessionState {
            scale: None,
            occupied: Some(&occupied),
            clip_notes: Some(&mut reader),
        };
        let err = compile_song_build_plan(&spec, &Map::new(), &tracks, &scenes, &mut session)
            .err()
            .unwrap();
        assert!(matches!(err, Stop::Error(e) if e.message == "timed out"));
    }

    #[test]
    fn compile_plan_rejects_a_duplicate_existing_track_name() {
        let spec = output::object(json!({"tracks": [{"name": "Bass"}]}));
        let tracks = output::object(json!({
            "tracks": [{"index": 0, "name": "Bass"}, {"index": 1, "name": "Bass"}]
        }));
        let err = compile_song_build_plan(
            &spec,
            &Map::new(),
            &tracks,
            &Map::new(),
            &mut SessionState::default(),
        )
        .err()
        .unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.code == "INVALID_ARGUMENT"
                && e.message == "track 'Bass' matches more than one existing track; rename the duplicates"
        ));
    }

    #[test]
    fn compile_plan_rejects_a_note_without_start_time() {
        let spec = output::object(json!({
            "tracks": [{"name": "Bass"}],
            "scenes": ["Intro"],
            "clips": {"Bass/Intro": {"notes": [{"pitch": 36, "duration": 1.0}]}},
        }));
        let err = compile_song_build_plan(
            &spec,
            &Map::new(),
            &Map::new(),
            &Map::new(),
            &mut SessionState::default(),
        )
        .err()
        .unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.code == "INVALID_ARGUMENT"
                && e.message == "clip 'Bass/Intro' notes[0] missing start_time"
        ));
    }

    #[test]
    fn compile_plan_seeds_chance_patterns_from_the_clip_key_like_python() {
        // Same literals as tests/test_song_build.py::test_compile_song_build_plan_seeds_chance_patterns_from_the_clip_key.
        let pattern = vec!["c3?"; 16].join(" ");
        for (track, scene, starts) in [
            (
                "Bass",
                "Intro",
                vec![0.25, 0.5, 0.75, 1.5, 1.75, 2.25, 3.75],
            ),
            ("Bäss", "Ïntro", vec![0.25, 1.25, 1.5, 2.0, 2.5, 2.75, 3.5]),
        ] {
            let spec = output::object(json!({
                "tracks": [{"name": track}],
                "scenes": [scene],
                "clips": {format!("{track}/{scene}"): {"length": 4.0, "pattern": pattern}},
            }));
            let plan = compile_song_build_plan(
                &spec,
                &Map::new(),
                &Map::new(),
                &Map::new(),
                &mut SessionState::default(),
            )
            .ok()
            .unwrap();
            let steps = plan["steps"].as_array().unwrap();
            let got: Vec<f64> = steps[steps.len() - 1]["args"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n["start_time"].as_f64().unwrap())
                .collect();
            assert_eq!(got, starts);
        }
    }

    #[test]
    fn toml_spec_keeps_clip_order() {
        let dir = std::env::temp_dir().join(format!("song-build-toml-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.toml");
        fs::write(
            &path,
            "[clips.\"Zed/Intro\"]\nlength = 4.0\n[clips.\"Alpha/Intro\"]\nlength = 4.0\n",
        )
        .unwrap();
        let spec = load_song_spec(path.to_str().unwrap()).ok().unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let keys: Vec<&String> = spec["clips"].as_object().unwrap().keys().collect();
        assert_eq!(keys, vec!["Zed/Intro", "Alpha/Intro"]);
    }
}
