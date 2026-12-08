//! Remix pattern generation (drums, bass, chords), as in `src/ableton_cli/remix/generators.py`.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::pystr;

use super::harmony::{Chord, HarmonyFailure, Key, parse_key, parse_progression, progression_notes};
use super::manifest::{load_manifest, remix_error, resolve_manifest_path, save_manifest};
use super::pattern_library::{
    BASS_PATTERN_NAMES, BEATS_PER_BAR, DRUM_STYLE_NAMES, bass_pattern_notes, drum_pattern_notes,
};
use super::pyrand::PyRandom;

pub const MAX_BARS: i64 = 256;
pub const DEFAULT_BARS: i64 = 4;
pub const DEFAULT_BASS_OCTAVE_PITCH: i64 = 36;
pub const DEFAULT_CHORD_BASE_PITCH: i64 = 60;

fn validated_bars(bars: i64) -> Result<i64, Stop> {
    if !(1..=MAX_BARS).contains(&bars) {
        return Err(remix_error(
            format!("bars must be between 1 and {MAX_BARS}, got {bars}"),
            format!("Use --bars in [1, {MAX_BARS}]."),
        )
        .into());
    }
    Ok(bars)
}

fn section_bars(manifest: &Map<String, Value>, section: &str) -> Result<i64, Stop> {
    let sections = manifest
        .get("sections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for entry in &sections {
        if entry.get("name").and_then(Value::as_str) == Some(section) {
            let start = entry
                .get("start_bar")
                .and_then(Value::as_i64)
                .ok_or(Stop::Fallback)?;
            let end = entry
                .get("end_bar")
                .and_then(Value::as_i64)
                .ok_or(Stop::Fallback)?;
            return Ok(end - start + 1);
        }
    }
    let known: BTreeSet<String> = sections
        .iter()
        .map(|entry| {
            entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("None")
                .to_string()
        })
        .collect();
    let known_str = if known.is_empty() {
        "(none)".to_string()
    } else {
        known.into_iter().collect::<Vec<_>>().join(", ")
    };
    Err(remix_error(
        format!("unknown section: {}", pystr::repr_str(section)),
        format!("Run 'ableton-cli remix plan' first, or use one of: {known_str}."),
    )
    .into())
}

fn resolve_bars(
    manifest: &Map<String, Value>,
    section: Option<&str>,
    bars: Option<i64>,
) -> Result<i64, Stop> {
    if let Some(sec) = section {
        if bars.is_some() {
            return Err(remix_error(
                "pass either --section or --bars, not both",
                "Section length already determines the bar count.",
            )
            .into());
        }
        return validated_bars(section_bars(manifest, sec)?);
    }
    validated_bars(bars.unwrap_or(DEFAULT_BARS))
}

fn resolve_key(manifest: &Map<String, Value>, key: Option<&str>) -> Result<Key, Stop> {
    let text = match key {
        Some(k) if !k.is_empty() => k.to_string(),
        Some(_) => manifest
            .get("target_key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        None => manifest
            .get("target_key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    };
    // Note: in Python `text = key if key is not None else manifest.get("target_key")`, then `if not text:`.
    let effective = match key {
        Some(k) => k,
        None => manifest
            .get("target_key")
            .and_then(Value::as_str)
            .unwrap_or(""),
    };
    let _ = text;
    if effective.is_empty() {
        return Err(remix_error(
            "no key available",
            "Pass --key 'F minor' or run 'ableton-cli remix set-target --key'.",
        )
        .into());
    }
    parse_key(effective).map_err(|err| match err {
        HarmonyFailure::Error(msg) => {
            remix_error(msg, "Use a key like 'F minor' or 'Bb dorian'.").into()
        }
        HarmonyFailure::Fallback => Stop::Fallback,
    })
}

fn same_slot(existing: &Value, asset: &Map<String, Value>) -> bool {
    existing.get("kind") == asset.get("kind") && existing.get("section") == asset.get("section")
}

fn record_asset(
    manifest_path: &str,
    manifest: &mut Map<String, Value>,
    asset: &Map<String, Value>,
) -> Result<(), Stop> {
    let existing = manifest
        .get("generated_assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut updated: Vec<Value> = existing
        .into_iter()
        .filter(|item| !same_slot(item, asset))
        .collect();
    updated.push(Value::Object(asset.clone()));
    manifest.insert("generated_assets".to_string(), Value::Array(updated));
    save_manifest(manifest_path, manifest)?;
    Ok(())
}

fn latest_asset(
    manifest: &Map<String, Value>,
    kind: &str,
    section: Option<&str>,
) -> Option<Map<String, Value>> {
    let assets = manifest.get("generated_assets")?.as_array()?;
    for item in assets.iter().rev() {
        if item.get("kind").and_then(Value::as_str) != Some(kind) {
            continue;
        }
        if let Some(sec) = section {
            let item_sec = item.get("section").and_then(Value::as_str);
            if item_sec.is_some() && item_sec != Some(sec) {
                continue;
            }
        }
        if let Some(obj) = item.as_object() {
            return Some(obj.clone());
        }
    }
    None
}

pub fn apply_steps(
    track: i64,
    clip: i64,
    length_beats: f64,
    notes: Vec<Value>,
    label: &str,
) -> Vec<Value> {
    vec![
        json!({
            "name": "create_clip",
            "args": {"track": track, "clip": clip, "length": length_beats},
            "label": format!("{label}: create clip"),
        }),
        json!({
            "name": "replace_clip_notes",
            "args": {"track": track, "clip": clip, "notes": notes},
            "label": format!("{label}: write notes"),
        }),
    ]
}

pub fn generate_drums(
    project: &str,
    style: &str,
    section: Option<&str>,
    bars: Option<i64>,
    humanize: f64,
    seed: Option<i64>,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let bar_count = resolve_bars(&manifest, section, bars)?;
    let mut rng = seed.map(PyRandom::seed_i64);
    let notes = drum_pattern_notes(style, bar_count, humanize, rng.as_mut()).map_err(|msg| {
        remix_error(
            msg,
            format!("Use --style with one of: {}.", DRUM_STYLE_NAMES.join(", ")),
        )
    })?;
    let note_values: Vec<Value> = notes.into_iter().map(Value::Object).collect();
    let asset = output::object(json!({
        "kind": "drums",
        "style": style,
        "section": section,
        "bars": bar_count,
        "length_beats": bar_count as f64 * BEATS_PER_BAR,
        "seed": seed,
        "note_count": note_values.len(),
    }));
    record_asset(&manifest_path, &mut manifest, &asset)?;
    let mut out = output::object(json!({ "project": manifest_path }));
    for (k, v) in asset {
        out.insert(k, v);
    }
    out.insert("pattern".to_string(), json!({ "notes": note_values }));
    Ok(out)
}

fn bass_pitch(pitch_class: i64) -> i64 {
    DEFAULT_BASS_OCTAVE_PITCH + pitch_class.rem_euclid(12)
}

fn bass_root_pitches(
    manifest: &Map<String, Value>,
    key: Option<&str>,
    bars: i64,
    section: Option<&str>,
    follow_chords: bool,
) -> Result<(Vec<i64>, String, String), Stop> {
    if follow_chords
        && let Some(chords_asset) = latest_asset(manifest, "chords", section)
        && let Some(roots_arr) = chords_asset
            .get("bar_root_pitch_classes")
            .and_then(Value::as_array)
        && !roots_arr.is_empty()
    {
        let mut roots = Vec::with_capacity(roots_arr.len());
        for v in roots_arr {
            roots.push(v.as_i64().ok_or(Stop::Fallback)?);
        }
        let pitches: Vec<i64> = (0..(bars as usize))
            .map(|bar| bass_pitch(roots[bar % roots.len()]))
            .collect();
        let key_label = chords_asset
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Ok((pitches, "chords".to_string(), key_label));
    }
    let resolved_key = resolve_key(manifest, key)?;
    let label = format!("{} {}", resolved_key.root, resolved_key.scale);
    let p = bass_pitch(resolved_key.root_pitch_class());
    Ok((vec![p; bars as usize], "key".to_string(), label))
}

#[allow(clippy::too_many_arguments)]
pub fn generate_bass(
    project: &str,
    pattern: &str,
    key: Option<&str>,
    section: Option<&str>,
    bars: Option<i64>,
    follow_chords: bool,
    humanize: f64,
    seed: Option<i64>,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let bar_count = resolve_bars(&manifest, section, bars)?;
    let (root_pitches, root_source, key_label) =
        bass_root_pitches(&manifest, key, bar_count, section, follow_chords)?;
    let mut rng = seed.map(PyRandom::seed_i64);
    let notes = bass_pattern_notes(
        pattern,
        &root_pitches,
        Some(bar_count),
        humanize,
        rng.as_mut(),
    )
    .map_err(|msg| {
        remix_error(
            msg,
            format!(
                "Use --pattern with one of: {}.",
                BASS_PATTERN_NAMES.join(", ")
            ),
        )
    })?;
    let note_values: Vec<Value> = notes.into_iter().map(Value::Object).collect();
    let asset = output::object(json!({
        "kind": "bass",
        "pattern_name": pattern,
        "section": section,
        "key": key_label,
        "root_source": root_source,
        "bars": bar_count,
        "length_beats": bar_count as f64 * BEATS_PER_BAR,
        "seed": seed,
        "note_count": note_values.len(),
    }));
    record_asset(&manifest_path, &mut manifest, &asset)?;
    let mut out = output::object(json!({ "project": manifest_path }));
    for (k, v) in asset {
        out.insert(k, v);
    }
    out.insert("pattern".to_string(), json!({ "notes": note_values }));
    Ok(out)
}

fn bar_roots(chords: &[Chord], bars_per_chord: f64, bars: i64) -> Vec<i64> {
    let mut roots = Vec::with_capacity(bars as usize);
    for bar in 0..(bars as usize) {
        let idx = (((bar as f64) / bars_per_chord) as usize).min(chords.len() - 1);
        let chord = &chords[idx];
        roots.push(chord.bass.unwrap_or(chord.root));
    }
    roots
}

#[allow(clippy::too_many_arguments)]
pub fn generate_chords(
    project: &str,
    progression: &str,
    key: Option<&str>,
    section: Option<&str>,
    bars_per_chord: f64,
    voicing: &str,
    base_pitch: i64,
    voice_leading: bool,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let resolved_key = resolve_key(&manifest, key)?;
    if !bars_per_chord.is_finite() {
        return Err(Stop::Fallback);
    }
    if bars_per_chord <= 0.0 {
        return Err(remix_error(
            format!(
                "bars_per_chord must be > 0, got {}",
                pystr::format_py_float(bars_per_chord)
            ),
            "Use --bars-per-chord > 0.",
        )
        .into());
    }
    let chords = parse_progression(progression, Some(&resolved_key)).map_err(|err| match err {
        HarmonyFailure::Error(msg) => remix_error(
            msg,
            "Use roman numerals like 'i-VI-III-VII' with --key, or symbols like 'Cmaj7 A7'.",
        )
        .into(),
        HarmonyFailure::Fallback => Stop::Fallback,
    })?;
    let notes = progression_notes(
        &chords,
        bars_per_chord * BEATS_PER_BAR,
        base_pitch,
        voicing,
        voice_leading,
    )
    .map_err(|err| match err {
        HarmonyFailure::Error(msg) => {
            remix_error(msg, "Try a different --voicing or a lower --base-pitch.").into()
        }
        HarmonyFailure::Fallback => Stop::Fallback,
    })?;
    let note_values: Vec<Value> = notes.into_iter().map(Value::Object).collect();
    let raw_bars = ((chords.len() as f64) * bars_per_chord).round_ties_even() as i64;
    let bar_count = validated_bars(raw_bars.max(1))?;
    let chord_values: Vec<Value> = chords.iter().map(Chord::to_value).collect();
    let roots = bar_roots(&chords, bars_per_chord, bar_count);

    let asset = output::object(json!({
        "kind": "chords",
        "section": section,
        "progression": progression,
        "chords": chord_values,
        "bar_root_pitch_classes": roots,
        "key": format!("{} {}", resolved_key.root, resolved_key.scale),
        "voicing": voicing,
        "bars": bar_count,
        "length_beats": bar_count as f64 * BEATS_PER_BAR,
        "note_count": note_values.len(),
    }));
    record_asset(&manifest_path, &mut manifest, &asset)?;
    let mut out = output::object(json!({ "project": manifest_path }));
    for (k, v) in asset {
        out.insert(k, v);
    }
    out.insert("pattern".to_string(), json!({ "notes": note_values }));
    Ok(out)
}
