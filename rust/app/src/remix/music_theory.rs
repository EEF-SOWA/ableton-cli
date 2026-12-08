//! Pure music-theory note transforms, as in `src/ableton_cli/music_theory.py`.

#![allow(dead_code)]

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::pystr;

use super::pyrand::PyRandom;

pub const NOTE_PITCH_MIN: i64 = 0;
pub const NOTE_PITCH_MAX: i64 = 127;
pub const NOTE_VELOCITY_MIN: i64 = 1;
pub const NOTE_VELOCITY_MAX: i64 = 127;

const BEATS_PER_WHOLE_NOTE: f64 = 4.0;
const TRIPLET_FACTOR: f64 = 2.0 / 3.0;
const CHORD_EPSILON: f64 = 1e-9;

pub type Note = Map<String, Value>;

pub fn scale_intervals(scale: &str) -> Option<&'static [i64]> {
    match scale {
        "major" => Some(&[0, 2, 4, 5, 7, 9, 11]),
        "natural_minor" => Some(&[0, 2, 3, 5, 7, 8, 10]),
        "harmonic_minor" => Some(&[0, 2, 3, 5, 7, 8, 11]),
        "melodic_minor" => Some(&[0, 2, 3, 5, 7, 9, 11]),
        "dorian" => Some(&[0, 2, 3, 5, 7, 9, 10]),
        "phrygian" => Some(&[0, 1, 3, 5, 7, 8, 10]),
        "lydian" => Some(&[0, 2, 4, 6, 7, 9, 11]),
        "mixolydian" => Some(&[0, 2, 4, 5, 7, 9, 10]),
        "locrian" => Some(&[0, 1, 3, 5, 6, 8, 10]),
        "major_pentatonic" => Some(&[0, 2, 4, 7, 9]),
        "minor_pentatonic" => Some(&[0, 3, 5, 7, 10]),
        _ => None,
    }
}

pub const ALL_SCALE_NAMES: &[&str] = &[
    "dorian",
    "harmonic_minor",
    "locrian",
    "lydian",
    "major",
    "major_pentatonic",
    "melodic_minor",
    "minor_pentatonic",
    "mixolydian",
    "natural_minor",
    "phrygian",
];

pub fn root_pitch_class(root: &str) -> Result<i64, String> {
    let key = pystr::strip(root).to_lowercase();
    match key.as_str() {
        "c" => Ok(0),
        "c#" | "db" => Ok(1),
        "d" => Ok(2),
        "d#" | "eb" => Ok(3),
        "e" => Ok(4),
        "f" => Ok(5),
        "f#" | "gb" => Ok(6),
        "g" => Ok(7),
        "g#" | "ab" => Ok(8),
        "a" => Ok(9),
        "a#" | "bb" => Ok(10),
        "b" => Ok(11),
        _ => Err(format!("Unknown root note: {}", pystr::repr_str(root))),
    }
}

pub fn parse_grid_to_beats(grid: &str) -> Result<f64, String> {
    let text = pystr::strip(grid);
    let upper = text.to_ascii_uppercase();
    let triplet = upper.ends_with('T');
    let core = if triplet {
        &text[..text.len() - 1]
    } else {
        text
    };
    let parts: Vec<&str> = core.split('/').collect();
    if parts.len() != 2 {
        return Err(format!("Invalid grid value: {}", pystr::repr_str(grid)));
    }
    let Ok(numerator) = parts[0].trim().parse::<f64>() else {
        return Err(format!("Invalid grid value: {}", pystr::repr_str(grid)));
    };
    let Ok(denominator) = parts[1].trim().parse::<f64>() else {
        return Err(format!("Invalid grid value: {}", pystr::repr_str(grid)));
    };
    if !numerator.is_finite() || !denominator.is_finite() || numerator <= 0.0 || denominator <= 0.0
    {
        return Err(format!("Invalid grid value: {}", pystr::repr_str(grid)));
    }
    let mut beats = (numerator / denominator) * BEATS_PER_WHOLE_NOTE;
    if triplet {
        beats *= TRIPLET_FACTOR;
    }
    Ok(beats)
}

pub fn scale_pitches(root: &str, scale: &str, low: i64, high: i64) -> Result<Vec<i64>, String> {
    let Some(intervals) = scale_intervals(scale) else {
        return Err(format!("Unknown scale: {}", pystr::repr_str(scale)));
    };
    let pitch_class = root_pitch_class(root)?;
    let mut pitches = BTreeSet::new();
    let mut octave_base = low - low.rem_euclid(12) - 12;
    while octave_base <= high + 12 {
        for &interval in intervals {
            let pitch = octave_base + pitch_class + interval;
            if (low..=high).contains(&pitch) {
                pitches.insert(pitch);
            }
        }
        octave_base += 12;
    }
    Ok(pitches.into_iter().collect())
}

pub fn transpose_in_scale(
    notes: &[Note],
    root: &str,
    scale: &str,
    degrees: i64,
) -> Result<Vec<Note>, String> {
    let pitches = scale_pitches(root, scale, NOTE_PITCH_MIN, NOTE_PITCH_MAX)?;
    if pitches.is_empty() {
        return Err("Scale produced no pitches in the valid MIDI range".to_string());
    }
    let mut result = Vec::with_capacity(notes.len());
    let mut offending = Vec::new();
    for (index, note) in notes.iter().enumerate() {
        let pitch = note.get("pitch").and_then(Value::as_i64).unwrap_or(0);
        let nearest_index = (0..pitches.len())
            .min_by_key(|&idx| ((pitches[idx] - pitch).abs(), pitches[idx]))
            .unwrap_or(0);
        let new_index = nearest_index as isize + degrees as isize;
        if new_index < 0 || new_index >= pitches.len() as isize {
            offending.push(index);
            result.push(note.clone());
            continue;
        }
        let mut new_note = note.clone();
        new_note.insert("pitch".to_string(), json!(pitches[new_index as usize]));
        result.push(new_note);
    }
    if !offending.is_empty() {
        let joined: Vec<String> = offending.iter().map(usize::to_string).collect();
        return Err(format!(
            "transpose-in-scale would move notes out of range at indices: [{}]",
            joined.join(", ")
        ));
    }
    Ok(result)
}

fn group_into_chords(notes: &[Note]) -> Vec<Vec<Note>> {
    let mut groups: Vec<Vec<Note>> = Vec::new();
    let mut group_starts: Vec<f64> = Vec::new();
    for note in notes {
        let start = note
            .get("start_time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mut matched = false;
        for (group_index, &group_start) in group_starts.iter().enumerate() {
            if (group_start - start).abs() <= CHORD_EPSILON {
                groups[group_index].push(note.clone());
                matched = true;
                break;
            }
        }
        if !matched {
            group_starts.push(start);
            groups.push(vec![note.clone()]);
        }
    }
    groups
}

fn py_shuffle(items: &mut [Note], rng: &mut PyRandom) {
    // CPython's `Random.shuffle`: Fisher-Yates from end to 1 using `_randbelow(i + 1)`.
    for i in (1..items.len()).rev() {
        let j = rng.randbelow((i + 1) as u32) as usize;
        items.swap(i, j);
    }
}

pub fn arpeggiate(
    notes: &[Note],
    mode: &str,
    rate_beats: f64,
    gate: f64,
    rng: &mut PyRandom,
) -> Result<Vec<Note>, String> {
    if !matches!(mode, "up" | "down" | "updown" | "random") {
        return Err(format!(
            "Unknown arpeggiate mode: {}",
            pystr::repr_str(mode)
        ));
    }
    let mut result = Vec::new();
    for chord in group_into_chords(notes) {
        let start = chord[0]
            .get("start_time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mut ordered = chord;
        match mode {
            "up" => ordered.sort_by_key(|n| n.get("pitch").and_then(Value::as_i64).unwrap_or(0)),
            "down" => ordered.sort_by_key(|n| {
                std::cmp::Reverse(n.get("pitch").and_then(Value::as_i64).unwrap_or(0))
            }),
            "updown" => {
                ordered.sort_by_key(|n| n.get("pitch").and_then(Value::as_i64).unwrap_or(0));
                if ordered.len() > 2 {
                    let mid: Vec<Note> = ordered[1..ordered.len() - 1]
                        .iter()
                        .rev()
                        .cloned()
                        .collect();
                    ordered.extend(mid);
                }
            }
            "random" => py_shuffle(&mut ordered, rng),
            _ => unreachable!(),
        }
        for (step, note) in ordered.into_iter().enumerate() {
            let mut new_note = note;
            new_note.insert(
                "start_time".to_string(),
                json!(start + step as f64 * rate_beats),
            );
            new_note.insert("duration".to_string(), json!(rate_beats * gate));
            result.push(new_note);
        }
    }
    Ok(result)
}

pub fn bjorklund(steps: usize, pulses: usize) -> Result<Vec<bool>, String> {
    if steps == 0 {
        return Err("steps must be > 0".to_string());
    }
    if pulses > steps {
        return Err("pulses must be between 0 and steps".to_string());
    }
    if pulses == 0 {
        return Ok(vec![false; steps]);
    }
    if pulses == steps {
        return Ok(vec![true; steps]);
    }
    let mut counts: Vec<usize> = Vec::new();
    let mut remainders: Vec<usize> = vec![pulses];
    let mut divisor = steps - pulses;
    let mut level: usize = 0;
    loop {
        counts.push(divisor / remainders[level]);
        remainders.push(divisor % remainders[level]);
        divisor = remainders[level];
        level += 1;
        if remainders[level] <= 1 {
            break;
        }
    }
    counts.push(divisor);

    fn build(level_index: isize, counts: &[usize], remainders: &[usize], pattern: &mut Vec<bool>) {
        if level_index == -1 {
            pattern.push(false);
        } else if level_index == -2 {
            pattern.push(true);
        } else {
            let idx = level_index as usize;
            for _ in 0..counts[idx] {
                build(level_index - 1, counts, remainders, pattern);
            }
            if remainders[idx] != 0 {
                build(level_index - 2, counts, remainders, pattern);
            }
        }
    }

    let mut pattern = Vec::new();
    build(level as isize, &counts, &remainders, &mut pattern);
    let first_pulse = pattern.iter().position(|&b| b).unwrap_or(0);
    let mut rotated = pattern[first_pulse..].to_vec();
    rotated.extend_from_slice(&pattern[..first_pulse]);
    Ok(rotated)
}

pub fn rotate_pattern(pattern: &[bool], rotate: isize) -> Vec<bool> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let len = pattern.len() as isize;
    let rot = rotate.rem_euclid(len) as usize;
    let mut out = pattern[rot..].to_vec();
    out.extend_from_slice(&pattern[..rot]);
    out
}

pub fn euclidean_notes(
    pitch: i64,
    steps: usize,
    pulses: usize,
    rotate: isize,
    length: f64,
    velocity: i64,
) -> Result<Vec<Note>, String> {
    if !(NOTE_PITCH_MIN..=NOTE_PITCH_MAX).contains(&pitch) {
        return Err(format!(
            "pitch {pitch} is outside [{NOTE_PITCH_MIN}, {NOTE_PITCH_MAX}]"
        ));
    }
    if !(NOTE_VELOCITY_MIN..=NOTE_VELOCITY_MAX).contains(&velocity) {
        return Err(format!(
            "velocity {velocity} is outside [{NOTE_VELOCITY_MIN}, {NOTE_VELOCITY_MAX}]"
        ));
    }
    if length <= 0.0 {
        return Err("length must be > 0".to_string());
    }
    let pattern = rotate_pattern(&bjorklund(steps, pulses)?, rotate);
    let step_beats = length / steps as f64;
    let mut notes = Vec::new();
    for (index, hit) in pattern.into_iter().enumerate() {
        if !hit {
            continue;
        }
        let mut n = Map::new();
        n.insert("pitch".to_string(), json!(pitch));
        n.insert("start_time".to_string(), json!(index as f64 * step_beats));
        n.insert("duration".to_string(), json!(step_beats));
        n.insert("velocity".to_string(), json!(velocity));
        n.insert("mute".to_string(), json!(false));
        notes.push(n);
    }
    Ok(notes)
}

pub fn ratchet_notes(
    notes: &[Note],
    division: usize,
    probability: f64,
    rng: &mut PyRandom,
) -> Result<Vec<Note>, String> {
    if division < 1 {
        return Err("division must be >= 1".to_string());
    }
    let mut result = Vec::new();
    for note in notes {
        let start = note
            .get("start_time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let dur = note.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        let sub_duration = dur / division as f64;
        for step in 0..division {
            if step > 0 && rng.random() >= probability {
                continue;
            }
            let mut new_note = note.clone();
            new_note.insert(
                "start_time".to_string(),
                json!(start + step as f64 * sub_duration),
            );
            new_note.insert("duration".to_string(), json!(sub_duration));
            result.push(new_note);
        }
    }
    Ok(result)
}

pub fn retrograde_notes(notes: &[Note], loop_length: f64) -> Result<Vec<Note>, String> {
    let mut result = Vec::with_capacity(notes.len());
    for note in notes {
        let start = note
            .get("start_time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let dur = note.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        let end_time = start + dur;
        if end_time > loop_length {
            return Err(format!(
                "note ending at {end_time} extends beyond loop_length {loop_length}"
            ));
        }
        let mut new_note = note.clone();
        new_note.insert("start_time".to_string(), json!(loop_length - end_time));
        result.push(new_note);
    }
    result.sort_by(|a, b| {
        let sa = a.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        let sb = b.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        sa.total_cmp(&sb)
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffle_matches_cpython_random_shuffle() {
        let pitches = |notes: &[Note]| -> Vec<i64> {
            notes
                .iter()
                .map(|note| note["pitch"].as_i64().unwrap())
                .collect()
        };
        // Python: `x = list(range(60, 65)); random.Random(42).shuffle(x)`.
        let mut notes: Vec<Note> = (60..65)
            .map(|pitch| serde_json::from_value(json!({"pitch": pitch})).unwrap())
            .collect();
        py_shuffle(&mut notes, &mut PyRandom::seed_i64(42));
        assert_eq!(pitches(&notes), vec![63, 61, 62, 64, 60]);

        // Python: `x = list(range(10)); random.Random(7).shuffle(x)`.
        let mut notes: Vec<Note> = (0..10)
            .map(|pitch| serde_json::from_value(json!({"pitch": pitch})).unwrap())
            .collect();
        py_shuffle(&mut notes, &mut PyRandom::seed_i64(7));
        assert_eq!(pitches(&notes), vec![8, 3, 1, 4, 7, 0, 9, 6, 2, 5]);
    }

    #[test]
    fn bjorklund_and_euclidean_notes_work() {
        assert_eq!(
            bjorklund(8, 3).unwrap(),
            vec![true, false, false, true, false, false, true, false]
        );
        let notes = euclidean_notes(36, 8, 3, 1, 4.0, 100).unwrap();
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0]["pitch"], 36);
    }

    #[test]
    fn scale_pitches_and_transpose_work() {
        let pitches = scale_pitches("C", "major", 60, 72).unwrap();
        assert_eq!(pitches, vec![60, 62, 64, 65, 67, 69, 71, 72]);

        let mut note = Map::new();
        note.insert("pitch".to_string(), json!(60));
        note.insert("start_time".to_string(), json!(0.0));
        note.insert("duration".to_string(), json!(1.0));
        note.insert("velocity".to_string(), json!(100));
        note.insert("mute".to_string(), json!(false));
        let transposed = transpose_in_scale(&[note], "C", "major", 2).unwrap();
        assert_eq!(transposed[0]["pitch"], 64);
    }
}
