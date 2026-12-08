//! Pure groove profile application onto MIDI notes, matching `src/ableton_cli/groove_apply.py`.

use std::fs;

use serde_json::{Map, Value, json};

use crate::audio_engine::groove::{BEATS_PER_BAR, parse_grid_to_beats};
use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remix::music_theory::{NOTE_VELOCITY_MAX, NOTE_VELOCITY_MIN};
use crate::remix::pyrand::py_round_int;

/// Reads and validates a groove profile JSON file produced by `audio groove extract --out`.
pub fn load_groove_profile(path: &str) -> Result<Map<String, Value>, Stop> {
    let text = fs::read_to_string(path).map_err(|_| {
        AppError::invalid_argument(
            format!("groove_file could not be read: {}", pystr::path_str(path)),
            "Pass a path produced by 'audio groove extract --out'.",
        )
    })?;
    let Ok(payload) = serde_json::from_str::<Value>(&text) else {
        // Leave exact JSONDecoder error wording (`exc.msg`) to the original.
        return Err(Stop::Fallback);
    };
    let Some(obj) = payload.as_object() else {
        return Err(AppError::invalid_argument(
            "groove_file must contain a {grid, slots} groove profile object",
            "Pass a path produced by 'audio groove extract --out'.",
        )
        .into());
    };
    let has_grid = obj.get("grid").is_some_and(Value::is_string);
    let has_slots = obj.get("slots").is_some_and(Value::is_array);
    if !has_grid || !has_slots {
        return Err(AppError::invalid_argument(
            "groove_file must contain a {grid, slots} groove profile object",
            "Pass a path produced by 'audio groove extract --out'.",
        )
        .into());
    }
    Ok(obj.clone())
}

/// Applies `profile` timing offsets and velocity scaling onto `notes`.
pub fn apply_groove(
    notes: &[Map<String, Value>],
    profile: &Map<String, Value>,
    timing_amount: f64,
    velocity_amount: f64,
    beats_per_bar: f64,
) -> Result<Vec<Value>, Stop> {
    if !(0.0..=1.0).contains(&timing_amount) {
        return Err(AppError::invalid_argument(
            format!(
                "timing_amount must be in [0.0, 1.0], got {}",
                pystr::format_py_float(timing_amount)
            ),
            "Use a groove profile produced by 'audio groove extract'.",
        )
        .into());
    }
    if !(0.0..=1.0).contains(&velocity_amount) {
        return Err(AppError::invalid_argument(
            format!(
                "velocity_amount must be in [0.0, 1.0], got {}",
                pystr::format_py_float(velocity_amount)
            ),
            "Use a groove profile produced by 'audio groove extract'.",
        )
        .into());
    }
    let slots = profile
        .get("slots")
        .and_then(Value::as_array)
        .ok_or(Stop::Fallback)?;
    if slots.is_empty() {
        return Err(AppError::invalid_argument(
            "profile has no slots",
            "Use a groove profile produced by 'audio groove extract'.",
        )
        .into());
    }
    let grid = profile
        .get("grid")
        .and_then(Value::as_str)
        .ok_or(Stop::Fallback)?;
    let grid_beats = parse_grid_to_beats(grid).map_err(|msg| {
        AppError::invalid_argument(
            msg,
            "Use a groove profile produced by 'audio groove extract'.",
        )
    })?;
    let slots_per_bar = slots.len() as f64;

    let mut result = Vec::with_capacity(notes.len());
    for note in notes {
        let start = note
            .get("start_time")
            .and_then(Value::as_f64)
            .ok_or(Stop::Fallback)?;
        let position_in_bar = start.rem_euclid(beats_per_bar);
        // Stay in f64: Python's `round()` is exact for quotients past the i64 range.
        let slot_index = (position_in_bar / grid_beats)
            .round_ties_even()
            .rem_euclid(slots_per_bar) as usize;
        let slot = slots[slot_index].as_object().ok_or(Stop::Fallback)?;
        let timing_offset = slot
            .get("timing_offset")
            .and_then(Value::as_f64)
            .ok_or(Stop::Fallback)?;
        let velocity_scale = slot
            .get("velocity_scale")
            .and_then(Value::as_f64)
            .ok_or(Stop::Fallback)?;

        let mut new_note = note.clone();
        new_note.insert(
            "start_time".into(),
            json!(start + timing_offset * timing_amount),
        );
        if let Some(raw_vel) = note.get("velocity") {
            let vel = raw_vel.as_f64().ok_or(Stop::Fallback)?;
            let scale = 1.0 + (velocity_scale - 1.0) * velocity_amount;
            let scaled = (vel * scale).clamp(NOTE_VELOCITY_MIN as f64, NOTE_VELOCITY_MAX as f64);
            new_note.insert("velocity".into(), json!(py_round_int(scaled)));
        }
        result.push(Value::Object(new_note));
    }
    Ok(result)
}

pub fn apply_groove_default_bar(
    notes: &[Map<String, Value>],
    profile: &Map<String, Value>,
    timing_amount: f64,
    velocity_amount: f64,
) -> Result<Vec<Value>, Stop> {
    apply_groove(
        notes,
        profile,
        timing_amount,
        velocity_amount,
        BEATS_PER_BAR,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_timing_and_velocity_scaling_per_slot() {
        let mut slots = Vec::new();
        for idx in 0..16 {
            slots.push(json!({
                "position": idx as f64 * 0.25,
                "timing_offset": if idx % 2 == 1 { 0.03 } else { 0.0 },
                "velocity_scale": if idx % 2 == 1 { 0.5 } else { 1.0 },
            }));
        }
        let mut profile = Map::new();
        profile.insert("grid".into(), json!("1/16"));
        profile.insert("slots".into(), Value::Array(slots));

        let mut n1 = Map::new();
        n1.insert("pitch".into(), json!(60));
        n1.insert("start_time".into(), json!(0.0));
        n1.insert("duration".into(), json!(0.25));
        n1.insert("velocity".into(), json!(100));
        n1.insert("mute".into(), json!(false));

        let mut n2 = n1.clone();
        n2.insert("pitch".into(), json!(64));
        n2.insert("start_time".into(), json!(0.25));

        let shifted = apply_groove_default_bar(&[n1, n2], &profile, 1.0, 0.5)
            .ok()
            .unwrap();
        assert_eq!(shifted[0]["start_time"], 0.0);
        assert_eq!(shifted[0]["velocity"], 100);
        assert!((shifted[1]["start_time"].as_f64().unwrap() - 0.28).abs() < 1e-12);
        assert_eq!(shifted[1]["velocity"], 75);
    }
}
