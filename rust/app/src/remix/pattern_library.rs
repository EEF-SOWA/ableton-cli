//! Pure drum and bass pattern generators, as in `src/ableton_cli/pattern_library.py`.

use serde_json::{Map, Value, json};

use crate::pystr;

use super::music_theory::{
    NOTE_PITCH_MAX, NOTE_PITCH_MIN, NOTE_VELOCITY_MAX, NOTE_VELOCITY_MIN, Note,
};
use super::pyrand::{PyRandom, py_round_int, round6};

pub const STEPS_PER_BAR: usize = 16;
pub const BEATS_PER_BAR: f64 = 4.0;

pub const DRUM_STYLE_NAMES: &[&str] = &[
    "boom-bap",
    "breakbeat",
    "dnb",
    "four-on-floor",
    "house",
    "trap",
];

pub const BASS_PATTERN_NAMES: &[&str] = &[
    "driving",
    "four-floor",
    "offbeat",
    "rolling",
    "root-half",
    "sixteenths",
    "sustained",
];

struct DrumVoicePattern {
    pitch: i64,
    steps: &'static str,
    velocity: i64,
    ghost_velocity: i64,
}

fn drum_style_voices(style: &str) -> Option<&'static [DrumVoicePattern]> {
    match style {
        "dnb" => Some(&[
            DrumVoicePattern {
                pitch: 36,
                steps: "x.........x.....",
                velocity: 100,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 38,
                steps: "....x.......x..o",
                velocity: 112,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 42,
                steps: "x.o.x.o.x.o.x.o.",
                velocity: 76,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 51,
                steps: "..x...x...x...x.",
                velocity: 60,
                ghost_velocity: 45,
            },
        ]),
        "house" => Some(&[
            DrumVoicePattern {
                pitch: 36,
                steps: "x...x...x...x...",
                velocity: 100,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 39,
                steps: "....x.......x...",
                velocity: 104,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 42,
                steps: "..x...x...x...x.",
                velocity: 80,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 46,
                steps: "..............x.",
                velocity: 88,
                ghost_velocity: 45,
            },
        ]),
        "trap" => Some(&[
            DrumVoicePattern {
                pitch: 36,
                steps: "x.....x...x.....",
                velocity: 100,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 38,
                steps: "........x.......",
                velocity: 110,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 42,
                steps: "x.xoxxx.x.xoxxx.",
                velocity: 84,
                ghost_velocity: 45,
            },
        ]),
        "boom-bap" => Some(&[
            DrumVoicePattern {
                pitch: 36,
                steps: "x.......x.x.....",
                velocity: 100,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 38,
                steps: "....x..o....x...",
                velocity: 108,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 42,
                steps: "x.x.x.x.x.x.x.x.",
                velocity: 78,
                ghost_velocity: 45,
            },
        ]),
        "breakbeat" => Some(&[
            DrumVoicePattern {
                pitch: 36,
                steps: "x.......x..x....",
                velocity: 100,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 38,
                steps: "....x..o....x..o",
                velocity: 106,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 42,
                steps: "x.x.x.x.x.x.x.x.",
                velocity: 74,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 46,
                steps: "..............x.",
                velocity: 84,
                ghost_velocity: 45,
            },
        ]),
        "four-on-floor" => Some(&[
            DrumVoicePattern {
                pitch: 36,
                steps: "x...x...x...x...",
                velocity: 100,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 38,
                steps: "....x.......x...",
                velocity: 104,
                ghost_velocity: 45,
            },
            DrumVoicePattern {
                pitch: 42,
                steps: "x.x.x.x.x.x.x.x.",
                velocity: 78,
                ghost_velocity: 45,
            },
        ]),
        _ => None,
    }
}

fn bass_pattern_steps(pattern: &str) -> Option<&'static str> {
    match pattern {
        "sustained" => Some("x..............."),
        "root-half" => Some("x.......x......."),
        "four-floor" => Some("x...x...x...x..."),
        "offbeat" => Some("..x...x...x...x."),
        "driving" => Some("x.x.x.x.x.x.x.x."),
        "rolling" => Some("x.xx..x.x.xx..x."),
        "sixteenths" => Some("xxxxxxxxxxxxxxxx"),
        _ => None,
    }
}

fn py_str_list(items: &[&str]) -> String {
    let rendered: Vec<String> = items.iter().map(|s| pystr::repr_str(s)).collect();
    format!("[{}]", rendered.join(", "))
}

fn validate_common(bars: i64, gate: f64, humanize: f64) -> Result<(), String> {
    if bars < 1 {
        return Err("bars must be >= 1".to_string());
    }
    if !(0.0 < gate && gate <= 1.0) {
        return Err("gate must be in (0.0, 1.0]".to_string());
    }
    if !(0.0..=1.0).contains(&humanize) {
        return Err("humanize must be in [0.0, 1.0]".to_string());
    }
    Ok(())
}

fn make_note(pitch: i64, start: f64, duration: f64, velocity: i64) -> Result<Note, String> {
    if !(NOTE_PITCH_MIN..=NOTE_PITCH_MAX).contains(&pitch) {
        return Err(format!(
            "pitch {pitch} is outside [{NOTE_PITCH_MIN}, {NOTE_PITCH_MAX}]"
        ));
    }
    let mut note = Map::new();
    note.insert("pitch".to_string(), json!(pitch));
    note.insert("start_time".to_string(), json!(round6(start)));
    note.insert("duration".to_string(), json!(round6(duration)));
    note.insert(
        "velocity".to_string(),
        json!(velocity.clamp(NOTE_VELOCITY_MIN, NOTE_VELOCITY_MAX)),
    );
    note.insert("mute".to_string(), json!(false));
    Ok(note)
}

fn humanized(mut note: Note, humanize: f64, rng: Option<&mut PyRandom>, step_beats: f64) -> Note {
    let Some(rng) = rng else {
        return note;
    };
    if humanize <= 0.0 {
        return note;
    }
    let jitter = (rng.random() - 0.5) * humanize * step_beats * 0.5;
    let velocity_jitter = py_round_int((rng.random() - 0.5) * humanize * 24.0);
    let old_start = note
        .get("start_time")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let old_vel = note.get("velocity").and_then(Value::as_i64).unwrap_or(100);
    let start = (old_start + jitter).max(0.0);
    let velocity = (old_vel + velocity_jitter).clamp(NOTE_VELOCITY_MIN, NOTE_VELOCITY_MAX);
    note.insert("start_time".to_string(), json!(round6(start)));
    note.insert("velocity".to_string(), json!(velocity));
    note
}

fn sort_notes(notes: &mut [Note]) {
    notes.sort_by(|a, b| {
        let sa = a.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        let sb = b.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        sa.total_cmp(&sb).then_with(|| {
            let pa = a.get("pitch").and_then(Value::as_i64).unwrap_or(0);
            let pb = b.get("pitch").and_then(Value::as_i64).unwrap_or(0);
            pa.cmp(&pb)
        })
    });
}

pub fn drum_pattern_notes(
    style: &str,
    bars: i64,
    humanize: f64,
    mut rng: Option<&mut PyRandom>,
) -> Result<Vec<Note>, String> {
    let Some(voices) = drum_style_voices(style) else {
        return Err(format!(
            "unknown drum style {}; use one of {}",
            pystr::repr_str(style),
            py_str_list(DRUM_STYLE_NAMES)
        ));
    };
    let gate = 0.5;
    validate_common(bars, gate, humanize)?;
    let step_beats = BEATS_PER_BAR / STEPS_PER_BAR as f64;
    let mut notes = Vec::new();
    for voice_pattern in voices {
        for bar in 0..(bars as usize) {
            for (index, symbol) in voice_pattern.steps.bytes().enumerate() {
                if symbol == b'.' {
                    continue;
                }
                let velocity = if symbol == b'x' {
                    voice_pattern.velocity
                } else {
                    voice_pattern.ghost_velocity
                };
                let start = (bar * STEPS_PER_BAR + index) as f64 * step_beats;
                let base = make_note(voice_pattern.pitch, start, step_beats * gate, velocity)?;
                notes.push(humanized(base, humanize, rng.as_deref_mut(), step_beats));
            }
        }
    }
    sort_notes(&mut notes);
    Ok(notes)
}

pub fn bass_pattern_notes(
    pattern: &str,
    root_pitches: &[i64],
    bars: Option<i64>,
    humanize: f64,
    mut rng: Option<&mut PyRandom>,
) -> Result<Vec<Note>, String> {
    let Some(steps) = bass_pattern_steps(pattern) else {
        return Err(format!(
            "unknown bass pattern {}; use one of {}",
            pystr::repr_str(pattern),
            py_str_list(BASS_PATTERN_NAMES)
        ));
    };
    if root_pitches.is_empty() {
        return Err("root_pitches must not be empty".to_string());
    }
    let bar_count = bars.unwrap_or(root_pitches.len() as i64);
    let gate = 0.9;
    let velocity = 100;
    validate_common(bar_count, gate, humanize)?;
    let step_beats = BEATS_PER_BAR / STEPS_PER_BAR as f64;
    let step_bytes = steps.as_bytes();
    let hits: Vec<usize> = step_bytes
        .iter()
        .enumerate()
        .filter(|(_, b)| **b != b'.')
        .map(|(i, _)| i)
        .collect();

    let mut notes = Vec::new();
    for bar in 0..(bar_count as usize) {
        let pitch = root_pitches[bar % root_pitches.len()];
        for (pos, &index) in hits.iter().enumerate() {
            let next_index = if pos + 1 < hits.len() {
                hits[pos + 1]
            } else {
                STEPS_PER_BAR
            };
            let span = (next_index - index) as f64 * step_beats;
            let start = (bar * STEPS_PER_BAR + index) as f64 * step_beats;
            let vel = if step_bytes[index] == b'x' {
                velocity
            } else {
                (velocity as f64 * 0.6) as i64
            };
            let base = make_note(pitch, start, span * gate, vel)?;
            notes.push(humanized(base, humanize, rng.as_deref_mut(), step_beats));
        }
    }
    sort_notes(&mut notes);
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drum_and_bass_patterns_are_deterministic_and_seeded() {
        let a = drum_pattern_notes("house", 1, 0.0, None).unwrap();
        let b = drum_pattern_notes("house", 1, 0.0, None).unwrap();
        assert_eq!(a, b);
        assert!(!a.is_empty());

        let mut r1 = PyRandom::seed_i64(7);
        let mut r2 = PyRandom::seed_i64(7);
        let mut r3 = PyRandom::seed_i64(8);
        assert_eq!(
            drum_pattern_notes("trap", 1, 0.8, Some(&mut r1)).unwrap(),
            drum_pattern_notes("trap", 1, 0.8, Some(&mut r2)).unwrap()
        );
        assert_ne!(
            drum_pattern_notes("trap", 1, 0.8, Some(&mut r2)).unwrap(),
            drum_pattern_notes("trap", 1, 0.8, Some(&mut r3)).unwrap()
        );

        let bass = bass_pattern_notes("root-half", &[36], Some(1), 0.0, None).unwrap();
        assert_eq!(bass.len(), 2);
        assert_eq!(bass[0]["start_time"], 0.0);
        assert_eq!(bass[1]["start_time"], 2.0);
    }
}
