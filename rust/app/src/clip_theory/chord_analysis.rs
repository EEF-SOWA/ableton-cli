//! Conservative beat-window chord and key analysis, matching `src/ableton_cli/chord_analysis.py`.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::audio_engine::transient::round_digits;
use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remix::harmony::{HarmonyFailure, Key, parse_key};
use crate::remix::music_theory::scale_intervals;
use crate::remix::pyrand::{py_floordiv, round6};

pub const DEFAULT_WINDOW_BEATS: f64 = 4.0;
const MIN_CONFIDENCE: f64 = 0.6;

const PITCH_CLASS_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

const CHORD_TEMPLATES: [&str; 18] = [
    "", "m", "7", "maj7", "m7", "dim", "dim7", "m7b5", "aug", "sus2", "sus4", "6", "m6", "9",
    "maj9", "m9", "7sus4", "5",
];

const ROMAN: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];

fn template_intervals(quality: &str) -> &'static [i64] {
    match quality {
        "" => &[0, 4, 7],
        "m" => &[0, 3, 7],
        "7" => &[0, 4, 7, 10],
        "maj7" => &[0, 4, 7, 11],
        "m7" => &[0, 3, 7, 10],
        "dim" => &[0, 3, 6],
        "dim7" => &[0, 3, 6, 9],
        "m7b5" => &[0, 3, 6, 10],
        "aug" => &[0, 4, 8],
        "sus2" => &[0, 2, 7],
        "sus4" => &[0, 5, 7],
        "6" => &[0, 4, 7, 9],
        "m6" => &[0, 3, 7, 9],
        "9" => &[0, 4, 7, 10, 14],
        "maj9" => &[0, 4, 7, 11, 14],
        "m9" => &[0, 3, 7, 10, 14],
        "7sus4" => &[0, 5, 7, 10],
        "5" => &[0, 7],
        _ => unreachable!("unknown chord template"),
    }
}

fn is_minor_like(quality: &str) -> bool {
    matches!(
        quality,
        "m" | "m6" | "m7" | "m9" | "m11" | "m7b5" | "dim" | "dim7"
    )
}

#[derive(Clone)]
struct Rank {
    score: f64,
    confidence: f64,
    root_is_bass: i32,
    neg_template_len: isize,
    quality: &'static str,
}

impl Rank {
    fn cmp_rank(&self, other: &Self) -> Ordering {
        self.score
            .total_cmp(&other.score)
            .then_with(|| self.confidence.total_cmp(&other.confidence))
            .then_with(|| self.root_is_bass.cmp(&other.root_is_bass))
            .then_with(|| self.neg_template_len.cmp(&other.neg_template_len))
            .then_with(|| self.quality.cmp(other.quality))
    }
}

fn score_candidate(
    played: &BTreeSet<i64>,
    root: usize,
    quality: &'static str,
    bass_pitch_class: usize,
) -> Option<(Rank, f64)> {
    let template: BTreeSet<i64> = template_intervals(quality)
        .iter()
        .map(|&interval| (root as i64 + interval).rem_euclid(12))
        .collect();
    let matched = played.intersection(&template).count();
    let extra = played.difference(&template).count();
    let missing = template.difference(played).count();
    let confidence = matched as f64 / played.len().max(template.len()) as f64;
    if confidence < MIN_CONFIDENCE {
        return None;
    }
    let rank = Rank {
        score: matched as f64 - 0.5 * (extra + missing) as f64,
        confidence,
        root_is_bass: i32::from(root == bass_pitch_class),
        neg_template_len: -(template.len() as isize),
        quality,
    };
    Some((rank, confidence))
}

fn best_chord(pitch_classes: &[i64], bass_pitch_class: usize) -> Option<Map<String, Value>> {
    if pitch_classes.is_empty() {
        return None;
    }
    let played: BTreeSet<i64> = pitch_classes.iter().copied().collect();
    let mut best: Option<(Rank, usize, &'static str, f64)> = None;
    for root in 0..12 {
        for &quality in &CHORD_TEMPLATES {
            let Some((rank, confidence)) =
                score_candidate(&played, root, quality, bass_pitch_class)
            else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(best_rank, _, _, _)| rank.cmp_rank(best_rank) == Ordering::Greater)
            {
                best = Some((rank, root, quality, confidence));
            }
        }
    }
    let (_, best_root, best_quality, best_confidence) = best?;
    let mut chord = Map::new();
    chord.insert(
        "symbol".into(),
        json!(format!("{}{}", PITCH_CLASS_NAMES[best_root], best_quality)),
    );
    chord.insert("root".into(), json!(PITCH_CLASS_NAMES[best_root]));
    chord.insert("quality".into(), json!(best_quality));
    chord.insert("bass".into(), json!(PITCH_CLASS_NAMES[bass_pitch_class]));
    chord.insert("is_inversion".into(), json!(best_root != bass_pitch_class));
    chord.insert("confidence".into(), json!(round_digits(best_confidence, 3)));
    Some(chord)
}

fn roman_numeral(chord: Option<&Map<String, Value>>, key: Option<&Key>) -> Option<String> {
    let chord = chord?;
    let key = key?;
    let root_name = chord.get("root")?.as_str()?;
    let root = PITCH_CLASS_NAMES.iter().position(|&n| n == root_name)? as i64;
    let relative = (root - key.root_pitch_class()).rem_euclid(12);
    let scale = scale_intervals(&key.scale)?;
    let degree_idx = scale.iter().position(|&interval| interval == relative)?;
    let numeral = ROMAN[degree_idx];
    let quality = chord.get("quality")?.as_str()?;
    if quality == "dim" {
        return Some(format!("{}°", numeral.to_ascii_lowercase()));
    }
    if quality == "dim7" {
        return Some(format!("{}°7", numeral.to_ascii_lowercase()));
    }
    if is_minor_like(quality) {
        let suffix = quality.strip_prefix('m').unwrap_or(quality);
        return Some(format!("{}{suffix}", numeral.to_ascii_lowercase()));
    }
    Some(format!("{numeral}{quality}"))
}

fn outside_key(pitch_classes: &[i64], key: Option<&Key>) -> bool {
    let Some(key) = key else {
        return false;
    };
    let Some(scale) = scale_intervals(&key.scale) else {
        return false;
    };
    let root_pc = key.root_pitch_class();
    let allowed: BTreeSet<i64> = scale
        .iter()
        .map(|&interval| (root_pc + interval).rem_euclid(12))
        .collect();
    pitch_classes.iter().any(|pc| !allowed.contains(pc))
}

/// Slices `notes` into fixed beat windows and labels each window's harmony.
pub fn analyze_notes(
    notes: &[Map<String, Value>],
    key: Option<&str>,
    window_beats: f64,
) -> Result<Map<String, Value>, Stop> {
    if window_beats <= 0.0 {
        return Err(AppError::invalid_argument(
            format!(
                "window_beats must be > 0, got {}",
                pystr::format_py_float(window_beats)
            ),
            "Pass --window-beats > 0 and --key like 'F minor' or 'C'.",
        )
        .into());
    }
    let parsed_key = match key {
        None => None,
        Some(raw) => match parse_key(raw) {
            Ok(k) => Some(k),
            Err(HarmonyFailure::Error(msg)) => {
                return Err(AppError::invalid_argument(
                    msg,
                    "Pass --window-beats > 0 and --key like 'F minor' or 'C'.",
                )
                .into());
            }
            Err(HarmonyFailure::Fallback) => return Err(Stop::Fallback),
        },
    };

    let mut buckets: BTreeMap<i64, Vec<&Map<String, Value>>> = BTreeMap::new();
    for note in notes {
        let start = note
            .get("start_time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let index = py_floordiv(start, window_beats) as i64;
        buckets.entry(index).or_default().push(note);
    }

    let mut analyzed = Vec::with_capacity(buckets.len());
    let mut distinct_chords = BTreeSet::new();
    let mut chord_count = 0usize;
    let mut outside_key_window_count = 0usize;

    for (index, win_notes) in buckets {
        let mut pitches: Vec<i64> = win_notes
            .iter()
            .map(|n| n.get("pitch").and_then(Value::as_i64).unwrap_or(0))
            .collect();
        pitches.sort_unstable();
        let pitch_classes_set: BTreeSet<i64> = pitches.iter().map(|&p| p.rem_euclid(12)).collect();
        let pitch_classes: Vec<i64> = pitch_classes_set.into_iter().collect();
        let pitch_names: Vec<&str> = pitch_classes
            .iter()
            .map(|&pc| PITCH_CLASS_NAMES[pc as usize])
            .collect();
        let bass_pc = pitches[0].rem_euclid(12) as usize;
        let chord_match = best_chord(&pitch_classes, bass_pc);
        let roman = roman_numeral(chord_match.as_ref(), parsed_key.as_ref());
        let is_outside = outside_key(&pitch_classes, parsed_key.as_ref());

        if let Some(ref c) = chord_match {
            chord_count += 1;
            if let Some(sym) = c.get("symbol").and_then(Value::as_str) {
                distinct_chords.insert(sym.to_string());
            }
        }
        if is_outside {
            outside_key_window_count += 1;
        }

        let mut win = Map::new();
        win.insert(
            "start_time".into(),
            json!(round6(index as f64 * window_beats)),
        );
        win.insert(
            "end_time".into(),
            json!(round6((index + 1) as f64 * window_beats)),
        );
        win.insert("note_count".into(), json!(win_notes.len()));
        win.insert("pitches".into(), json!(pitches));
        win.insert("pitch_classes".into(), json!(pitch_classes));
        win.insert("pitch_names".into(), json!(pitch_names));
        win.insert(
            "chord".into(),
            chord_match.map(Value::Object).unwrap_or(Value::Null),
        );
        win.insert("roman_numeral".into(), json!(roman));
        win.insert("outside_key".into(), json!(is_outside));
        analyzed.push(Value::Object(win));
    }

    let distinct_list: Vec<String> = distinct_chords.into_iter().collect();
    let mut summary = Map::new();
    summary.insert("window_beats".into(), json!(window_beats));
    summary.insert("window_count".into(), json!(analyzed.len()));
    summary.insert("chord_count".into(), json!(chord_count));
    summary.insert("distinct_chords".into(), json!(distinct_list));
    summary.insert(
        "outside_key_window_count".into(),
        json!(outside_key_window_count),
    );
    summary.insert(
        "key".into(),
        match parsed_key {
            None => Value::Null,
            Some(k) => json!(format!("{} {}", k.root, k.scale)),
        },
    );

    let mut out = Map::new();
    out.insert("summary".into(), Value::Object(summary));
    out.insert("windows".into(), Value::Array(analyzed));
    Ok(out)
}

/// Formats `clip notes analyze` output for `--output human`.
pub fn format_chord_analysis_human(result: &Map<String, Value>) -> String {
    let summary = result.get("summary").and_then(Value::as_object);
    let window_count = summary
        .and_then(|s| s.get("window_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let chord_count = summary
        .and_then(|s| s.get("chord_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let distinct = summary
        .and_then(|s| s.get("distinct_chords"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-".to_string());

    let mut lines = vec![format!(
        "clip notes analyze: {window_count} windows, {chord_count} chords ({distinct})"
    )];
    if let Some(windows) = result.get("windows").and_then(Value::as_array) {
        for window in windows {
            let Some(w) = window.as_object() else {
                continue;
            };
            let start = w.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
            let end = w.get("end_time").and_then(Value::as_f64).unwrap_or(0.0);
            let symbol = w
                .get("chord")
                .and_then(Value::as_object)
                .and_then(|c| c.get("symbol"))
                .and_then(Value::as_str)
                .unwrap_or("-");
            let roman = w.get("roman_numeral").and_then(Value::as_str).unwrap_or("");
            let pitches = w
                .get("pitch_names")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            lines.push(format!(
                "  {start:>6.2}-{end:<6.2} {symbol:<8} {roman:<8} [{pitches}]"
            ));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(pitch: i64, start_time: f64) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("pitch".into(), json!(pitch));
        m.insert("start_time".into(), json!(start_time));
        m.insert("duration".into(), json!(1.0));
        m.insert("velocity".into(), json!(100));
        m.insert("mute".into(), json!(false));
        m
    }

    #[test]
    fn identifies_cmaj_and_am_with_roman_numerals() {
        let notes = vec![
            note(60, 0.0),
            note(64, 0.0),
            note(67, 0.0),
            note(57, 4.0),
            note(60, 4.0),
            note(64, 4.0),
        ];
        let result = analyze_notes(&notes, Some("C major"), 4.0).ok().unwrap();
        assert_eq!(result["summary"]["window_count"], 2);
        assert_eq!(result["summary"]["chord_count"], 2);
        assert_eq!(result["windows"][0]["chord"]["symbol"], "C");
        assert_eq!(result["windows"][0]["roman_numeral"], "I");
        assert_eq!(result["windows"][1]["chord"]["symbol"], "Am");
        assert_eq!(result["windows"][1]["roman_numeral"], "vi");
    }

    #[test]
    fn reports_null_chord_for_single_note_and_outside_key() {
        let notes = vec![note(61, 0.0)];
        let result = analyze_notes(&notes, Some("C major"), 4.0).ok().unwrap();
        assert!(result["windows"][0]["chord"].is_null());
        assert_eq!(result["windows"][0]["outside_key"], true);
        assert_eq!(result["summary"]["outside_key_window_count"], 1);
    }
}
