//! Pure chord/harmony vocabulary, voicings, and voice leading, as in `src/ableton_cli/harmony.py`.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::pystr;

use super::music_theory::{
    ALL_SCALE_NAMES, NOTE_PITCH_MAX, NOTE_PITCH_MIN, NOTE_VELOCITY_MAX, NOTE_VELOCITY_MIN, Note,
    root_pitch_class, scale_intervals,
};
use super::pyrand::round6;

pub const VOICINGS: &[&str] = &["close", "drop2", "drop3", "shell", "rootless", "quartal"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HarmonyFailure {
    Error(String),
    Fallback,
}

impl From<HarmonyFailure> for Stop {
    fn from(value: HarmonyFailure) -> Self {
        match value {
            HarmonyFailure::Error(msg) => {
                // Callers wrap in remix_error when needed.
                let _ = msg;
                Stop::Fallback
            }
            HarmonyFailure::Fallback => Stop::Fallback,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub symbol: String,
    pub root: i64,
    pub intervals: Vec<i64>,
    pub bass: Option<i64>,
    pub quality: String,
}

impl Chord {
    pub fn pitch_classes(&self) -> Vec<i64> {
        self.intervals
            .iter()
            .map(|&interval| (self.root + interval).rem_euclid(12))
            .collect()
    }

    pub fn to_value(&self) -> Value {
        json!({
            "symbol": self.symbol,
            "root": self.root,
            "quality": self.quality,
            "intervals": self.intervals,
            "pitch_classes": self.pitch_classes(),
            "bass": self.bass,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub root: String,
    pub scale: String,
}

impl Key {
    pub fn root_pitch_class(&self) -> i64 {
        root_pitch_class(&self.root).expect("Key::root already validated")
    }
}

fn degree_semitones(degree: i64) -> Option<i64> {
    match degree {
        1 => Some(0),
        2 => Some(2),
        3 => Some(4),
        4 => Some(5),
        5 => Some(7),
        6 => Some(9),
        7 => Some(11),
        9 => Some(14),
        11 => Some(17),
        13 => Some(21),
        _ => None,
    }
}

fn chord_quality_intervals(quality: &str) -> Option<&'static [i64]> {
    match quality {
        "" | "maj" | "M" => Some(&[0, 4, 7]),
        "m" | "min" => Some(&[0, 3, 7]),
        "dim" | "o" => Some(&[0, 3, 6]),
        "aug" | "+" => Some(&[0, 4, 8]),
        "5" => Some(&[0, 7]),
        "6" => Some(&[0, 4, 7, 9]),
        "m6" | "min6" => Some(&[0, 3, 7, 9]),
        "69" => Some(&[0, 4, 7, 9, 14]),
        "7" => Some(&[0, 4, 7, 10]),
        "maj7" | "M7" => Some(&[0, 4, 7, 11]),
        "m7" | "min7" => Some(&[0, 3, 7, 10]),
        "mmaj7" | "mM7" => Some(&[0, 3, 7, 11]),
        "m7b5" => Some(&[0, 3, 6, 10]),
        "dim7" | "o7" => Some(&[0, 3, 6, 9]),
        "9" => Some(&[0, 4, 7, 10, 14]),
        "maj9" | "M9" => Some(&[0, 4, 7, 11, 14]),
        "m9" | "min9" => Some(&[0, 3, 7, 10, 14]),
        "11" => Some(&[0, 7, 10, 14, 17]),
        "m11" => Some(&[0, 3, 7, 10, 14, 17]),
        "13" => Some(&[0, 4, 7, 10, 14, 21]),
        "maj13" => Some(&[0, 4, 7, 11, 14, 21]),
        "m13" => Some(&[0, 3, 7, 10, 14, 21]),
        "sus2" => Some(&[0, 2, 7]),
        "sus4" | "sus" => Some(&[0, 5, 7]),
        "7sus4" => Some(&[0, 5, 7, 10]),
        "7sus2" => Some(&[0, 2, 7, 10]),
        _ => None,
    }
}

/// Non-empty quality keys sorted by length descending (matching Python stable sort order).
const QUALITY_KEYS_BY_LENGTH: &[&str] = &[
    "mmaj7", "maj13", "7sus4", "7sus2", "min6", "maj7", "min7", "m7b5", "dim7", "maj9", "min9",
    "sus2", "sus4", "maj", "min", "dim", "aug", "mM7", "m11", "m13", "sus", "m6", "69", "M7", "m7",
    "o7", "M9", "m9", "11", "13", "M", "m", "o", "+", "5", "6", "7", "9",
];

fn key_mode_alias(mode: &str) -> Option<&'static str> {
    match mode {
        "major" | "maj" | "ionian" => Some("major"),
        "minor" | "min" | "m" | "aeolian" | "natural minor" => Some("natural_minor"),
        "harmonic minor" => Some("harmonic_minor"),
        "melodic minor" => Some("melodic_minor"),
        "major pentatonic" => Some("major_pentatonic"),
        "minor pentatonic" => Some("minor_pentatonic"),
        _ => None,
    }
}

pub fn parse_key(text: &str) -> Result<Key, HarmonyFailure> {
    let parts_ws: Vec<&str> = pystr::strip(text).split_whitespace().collect();
    if parts_ws.is_empty() {
        return Err(HarmonyFailure::Error("key must not be empty".to_string()));
    }
    let cleaned = parts_ws.join(" ");
    let (root, mode_raw) = match cleaned.split_once(' ') {
        Some((r, m)) => (r, m),
        None => (cleaned.as_str(), "major"),
    };
    if root_pitch_class(root).is_err() {
        return Err(HarmonyFailure::Error(format!(
            "unknown key root: {}",
            pystr::repr_str(root)
        )));
    }
    let mode_text = pystr::strip(mode_raw).to_lowercase();
    let scale = match key_mode_alias(&mode_text) {
        Some(alias) => alias.to_string(),
        None => mode_text.replace(' ', "_"),
    };
    if scale_intervals(&scale).is_none() {
        let sorted_scales: Vec<String> =
            ALL_SCALE_NAMES.iter().map(|s| pystr::repr_str(s)).collect();
        return Err(HarmonyFailure::Error(format!(
            "unknown key mode: {}; use one of [{}]",
            pystr::repr_str(&mode_text),
            sorted_scales.join(", ")
        )));
    }
    Ok(Key {
        root: root.to_string(),
        scale,
    })
}

fn split_root(symbol: &str) -> Result<(i64, &str), HarmonyFailure> {
    let mut chars = symbol.char_indices();
    let Some((_, first)) = chars.next() else {
        return Err(HarmonyFailure::Error(format!(
            "chord symbol must start with a note name: {}",
            pystr::repr_str(symbol)
        )));
    };
    if !matches!(first, 'A'..='G' | 'a'..='g') {
        return Err(HarmonyFailure::Error(format!(
            "chord symbol must start with a note name: {}",
            pystr::repr_str(symbol)
        )));
    }
    let mut end = first.len_utf8();
    if let Some((_, second)) = chars.next()
        && matches!(second, '#' | 'b')
    {
        end += second.len_utf8();
    }
    let pc = root_pitch_class(&symbol[..end]).expect("matched A-Ga-g + optional #/b");
    Ok((pc, &symbol[end..]))
}

fn apply_degree(
    intervals: &[i64],
    degree: i64,
    alteration: i64,
) -> Result<Vec<i64>, HarmonyFailure> {
    let Some(base) = degree_semitones(degree) else {
        return Err(HarmonyFailure::Error(format!(
            "unsupported chord degree: {degree}"
        )));
    };
    let target = base + alteration;
    let mut set: BTreeSet<i64> = intervals
        .iter()
        .copied()
        .filter(|&item| item.rem_euclid(12) != base.rem_euclid(12))
        .collect();
    set.insert(target);
    Ok(set.into_iter().collect())
}

fn remove_degree(intervals: &[i64], degree: i64) -> Result<Vec<i64>, HarmonyFailure> {
    let Some(base_raw) = degree_semitones(degree) else {
        return Err(HarmonyFailure::Error(format!(
            "unsupported chord degree: {degree}"
        )));
    };
    let base = base_raw.rem_euclid(12);
    Ok(intervals
        .iter()
        .copied()
        .filter(|&item| item.rem_euclid(12) != base)
        .collect())
}

fn apply_suspension(intervals: &[i64], degree: i64) -> Result<Vec<i64>, HarmonyFailure> {
    let Some(semitone) = degree_semitones(degree) else {
        return Err(HarmonyFailure::Fallback);
    };
    let mut set: BTreeSet<i64> = intervals
        .iter()
        .copied()
        .filter(|&item| !matches!(item.rem_euclid(12), 3 | 4))
        .collect();
    set.insert(semitone);
    Ok(set.into_iter().collect())
}

fn require_degree(kind: &str, degree: Option<i64>) -> Result<i64, HarmonyFailure> {
    degree.ok_or_else(|| {
        HarmonyFailure::Error(format!(
            "chord modifier {} needs a degree number",
            pystr::repr_str(kind)
        ))
    })
}

fn apply_modifier(
    intervals: &[i64],
    kind: &str,
    degree: Option<i64>,
) -> Result<Vec<i64>, HarmonyFailure> {
    match kind {
        "no" | "omit" => remove_degree(intervals, require_degree(kind, degree)?),
        "add" => apply_degree(intervals, require_degree(kind, degree)?, 0),
        "sus" => apply_suspension(intervals, degree.unwrap_or(4)),
        "b" | "#" | "+" => {
            let alteration = if kind == "b" { -1 } else { 1 };
            apply_degree(intervals, require_degree(kind, degree)?, alteration)
        }
        _ => Err(HarmonyFailure::Error(format!(
            "unsupported chord modifier: {}",
            pystr::repr_str(kind)
        ))),
    }
}

fn parse_modifiers(intervals: &[i64], text: &str) -> Result<Vec<i64>, HarmonyFailure> {
    let mut current = intervals.to_vec();
    let mut pos = 0;
    while pos < text.len() {
        let slice = &text[pos..];
        let kind: Option<&str> = ["add", "no", "omit", "sus", "alt", "#", "b", "+"]
            .into_iter()
            .find(|&k| slice.starts_with(k));
        let kind_len = kind.map_or(0, str::len);
        let after_kind = &slice[kind_len..];
        let digits_len = after_kind
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        // Non-ASCII digits: let Python's regex `\d+` handle them.
        if let Some(ch) = after_kind[digits_len..].chars().next()
            && !ch.is_ascii()
            && ch.is_numeric()
        {
            return Err(HarmonyFailure::Fallback);
        }
        let match_len = kind_len + digits_len;
        if match_len == 0 {
            return Err(HarmonyFailure::Error(format!(
                "unparseable chord modifier at {}",
                pystr::repr_str(slice)
            )));
        }
        let digits_str = &after_kind[..digits_len];
        if kind.is_none() && !digits_str.is_empty() {
            return Err(HarmonyFailure::Error(format!(
                "chord degree {} needs add/no/b/# before it",
                pystr::repr_str(digits_str)
            )));
        }
        let kind_str = kind.expect("checked match_len > 0 and kind.is_none() handled");
        let degree = if digits_str.is_empty() {
            None
        } else {
            Some(
                digits_str
                    .parse::<i64>()
                    .map_err(|_| HarmonyFailure::Fallback)?,
            )
        };
        if kind_str == "alt" {
            let step1 = apply_modifier(&current, "b", Some(9))?;
            current = apply_modifier(&step1, "#", Some(5))?;
        } else {
            current = apply_modifier(&current, kind_str, degree)?;
        }
        pos += match_len;
    }
    Ok(current)
}

pub fn parse_chord_symbol(symbol: &str) -> Result<Chord, HarmonyFailure> {
    let trimmed = pystr::strip(symbol);
    if trimmed.is_empty() {
        return Err(HarmonyFailure::Error(
            "chord symbol must not be empty".to_string(),
        ));
    }
    let mut text = trimmed;
    let mut bass: Option<i64> = None;
    if let Some((head, bass_text)) = trimmed.split_once('/') {
        text = head;
        match root_pitch_class(bass_text) {
            Ok(pc) => bass = Some(pc),
            Err(_) => {
                return Err(HarmonyFailure::Error(format!(
                    "unknown bass note in {}",
                    pystr::repr_str(symbol)
                )));
            }
        }
    }
    let (root, remainder) = split_root(text)?;
    let mut quality = "";
    for &candidate in QUALITY_KEYS_BY_LENGTH {
        if remainder.starts_with(candidate) {
            quality = candidate;
            break;
        }
    }
    let base_intervals = chord_quality_intervals(quality).expect("valid quality key");
    let intervals = parse_modifiers(base_intervals, &remainder[quality.len()..])?;
    Ok(Chord {
        symbol: trimmed.to_string(),
        root,
        intervals,
        bass,
        quality: quality.to_string(),
    })
}

fn roman_quality(numeral: &str, remainder: &str) -> &'static str {
    let is_minor = numeral.chars().all(|c| c.is_lowercase());
    if remainder.starts_with("o7") || remainder.starts_with("dim7") {
        "dim7"
    } else if remainder.starts_with('o') || remainder.starts_with("dim") {
        "dim"
    } else if remainder.starts_with('ø') || remainder.starts_with('%') {
        "m7b5"
    } else if remainder.starts_with('+') || remainder.starts_with("aug") {
        "aug"
    } else if is_minor {
        "m"
    } else {
        ""
    }
}

fn roman_suffix(remainder: &str) -> &str {
    for prefix in ["o7", "dim7", "o", "dim", "ø", "%", "+", "aug"] {
        if let Some(rest) = remainder.strip_prefix(prefix) {
            return rest;
        }
    }
    remainder
}

fn roman_degree(lower: &str) -> usize {
    match lower {
        "i" => 1,
        "ii" => 2,
        "iii" => 3,
        "iv" => 4,
        "v" => 5,
        "vi" => 6,
        "vii" => 7,
        _ => unreachable!("matched valid roman numeral"),
    }
}

fn roman_intervals(quality: &str, suffix: &str) -> Result<Vec<i64>, HarmonyFailure> {
    let combined = format!("{quality}{suffix}");
    if let Some(intervals) = chord_quality_intervals(&combined) {
        return Ok(intervals.to_vec());
    }
    if let Some(intervals) = chord_quality_intervals(suffix) {
        return Ok(intervals.to_vec());
    }
    let base = chord_quality_intervals(quality).expect("valid quality");
    parse_modifiers(base, suffix)
}

pub fn expand_roman_numeral(numeral: &str, key: &Key) -> Result<Chord, HarmonyFailure> {
    let text = pystr::strip(numeral);
    let (accidental, rest) = if let Some(r) = text.strip_prefix('#') {
        ("#", r)
    } else if let Some(r) = text.strip_prefix('b') {
        ("b", r)
    } else {
        ("", text)
    };
    const ROMAN_TOKENS: &[&str] = &[
        "iii", "ii", "iv", "i", "vii", "vi", "v", "III", "II", "IV", "I", "VII", "VI", "V",
    ];
    let Some(roman) = ROMAN_TOKENS.iter().copied().find(|&t| rest.starts_with(t)) else {
        return Err(HarmonyFailure::Error(format!(
            "unparseable roman numeral: {}",
            pystr::repr_str(numeral)
        )));
    };
    let remainder = &rest[roman.len()..];
    let degree = roman_degree(&roman.to_ascii_lowercase());
    let scale_ints = scale_intervals(&key.scale).expect("validated key scale");
    if degree > scale_ints.len() {
        return Err(HarmonyFailure::Error(format!(
            "scale {} has no degree {degree}; use a seven-note scale",
            pystr::repr_str(&key.scale)
        )));
    }
    let shift: i64 = match accidental {
        "#" => 1,
        "b" => -1,
        _ => 0,
    };
    let root = (key.root_pitch_class() + scale_ints[degree - 1] + shift).rem_euclid(12);
    let quality = roman_quality(roman, remainder);
    let suffix = roman_suffix(remainder);
    let intervals = if suffix.is_empty() {
        chord_quality_intervals(quality)
            .expect("valid quality")
            .to_vec()
    } else {
        roman_intervals(quality, suffix)?
    };
    Ok(Chord {
        symbol: text.to_string(),
        root,
        intervals,
        bass: None,
        quality: quality.to_string(),
    })
}

fn looks_like_roman(token: &str) -> bool {
    let stripped = token.trim_start_matches(['#', 'b']);
    stripped.starts_with(['i', 'I', 'v', 'V'])
}

pub fn parse_progression(text: &str, key: Option<&Key>) -> Result<Vec<Chord>, HarmonyFailure> {
    let trimmed = pystr::strip(text);
    let tokens: Vec<&str> = trimmed
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '|' | '>' | '-'))
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return Err(HarmonyFailure::Error(
            "progression must contain at least one chord".to_string(),
        ));
    }
    let mut chords = Vec::with_capacity(tokens.len());
    for token in tokens {
        if looks_like_roman(token) {
            let Some(k) = key else {
                return Err(HarmonyFailure::Error(format!(
                    "roman numeral {} needs a key; pass e.g. --key 'F minor'",
                    pystr::repr_str(token)
                )));
            };
            chords.push(expand_roman_numeral(token, k)?);
        } else {
            chords.push(parse_chord_symbol(token)?);
        }
    }
    Ok(chords)
}

fn close_pitches(chord: &Chord, base_pitch: i64) -> Vec<i64> {
    let mut root = base_pitch - base_pitch.rem_euclid(12) + chord.root;
    if root < base_pitch - 6 {
        root += 12;
    }
    chord
        .intervals
        .iter()
        .map(|&interval| root + interval)
        .collect()
}

fn drop_voicing(pitches: &[i64], position_from_top: usize) -> Vec<i64> {
    let mut ordered = pitches.to_vec();
    ordered.sort_unstable();
    if ordered.len() < position_from_top {
        return ordered;
    }
    let index = ordered.len() - position_from_top;
    ordered[index] -= 12;
    ordered.sort_unstable();
    ordered
}

fn shell_pitches(chord: &Chord, pitches: &[i64]) -> Vec<i64> {
    let mut keep = BTreeSet::new();
    keep.insert(0);
    for &interval in &chord.intervals {
        let mod12 = interval.rem_euclid(12);
        if matches!(mod12, 2..=5 | 10 | 11) {
            keep.insert(interval);
        }
    }
    let mut out: Vec<i64> = pitches
        .iter()
        .zip(chord.intervals.iter())
        .filter(|(_, interval)| keep.contains(interval))
        .map(|(&p, _)| p)
        .collect();
    out.sort_unstable();
    out
}

const QUARTAL_MAX_VOICES: usize = 4;

fn quartal_pitches(pitches: &[i64]) -> Vec<i64> {
    let mut ordered = pitches.to_vec();
    ordered.sort_unstable();
    ordered.truncate(QUARTAL_MAX_VOICES);
    if ordered.is_empty() {
        return ordered;
    }
    let mut stacked = vec![ordered[0]];
    for &pitch in &ordered[1..] {
        let mut candidate = pitch;
        let prev = *stacked.last().unwrap();
        while candidate - prev < 5 {
            candidate += 12;
        }
        stacked.push(candidate);
    }
    stacked
}

fn bass_pitch(bass_pc: i64, above: i64) -> i64 {
    let mut pitch = above - above.rem_euclid(12) + bass_pc;
    while pitch >= above {
        pitch -= 12;
    }
    pitch
}

fn clamped(pitches: Vec<i64>) -> Result<Vec<i64>, HarmonyFailure> {
    for &pitch in &pitches {
        if !(NOTE_PITCH_MIN..=NOTE_PITCH_MAX).contains(&pitch) {
            return Err(HarmonyFailure::Error(format!(
                "voicing produced pitch {pitch} outside [{NOTE_PITCH_MIN}, {NOTE_PITCH_MAX}]"
            )));
        }
    }
    Ok(pitches)
}

pub fn voice_chord(
    chord: &Chord,
    base_pitch: i64,
    voicing: &str,
) -> Result<Vec<i64>, HarmonyFailure> {
    if !VOICINGS.contains(&voicing) {
        let list: Vec<String> = VOICINGS.iter().map(|v| pystr::repr_str(v)).collect();
        return Err(HarmonyFailure::Error(format!(
            "unknown voicing {}; use one of [{}]",
            pystr::repr_str(voicing),
            list.join(", ")
        )));
    }
    let mut pitches = close_pitches(chord, base_pitch);
    match voicing {
        "drop2" => pitches = drop_voicing(&pitches, 2),
        "drop3" => pitches = drop_voicing(&pitches, 3),
        "shell" => pitches = shell_pitches(chord, &pitches),
        "rootless" => {
            pitches.sort_unstable();
            if pitches.len() > 1 {
                pitches = pitches[1..].to_vec();
            }
        }
        "quartal" => pitches = quartal_pitches(&pitches),
        _ => {}
    }
    if let Some(bass_pc) = chord.bass {
        let min_p = *pitches.iter().min().unwrap_or(&base_pitch);
        let bp = bass_pitch(bass_pc, min_p);
        pitches.insert(0, bp);
    }
    pitches.sort_unstable();
    clamped(pitches)
}

fn movement(previous: &[i64], candidate: &[i64]) -> i64 {
    if previous.is_empty() {
        return 0;
    }
    candidate
        .iter()
        .map(|&p| previous.iter().map(|&o| (p - o).abs()).min().unwrap_or(0))
        .sum()
}

fn fits_pitch_range(pitches: &[i64]) -> bool {
    pitches
        .iter()
        .all(|&p| (NOTE_PITCH_MIN..=NOTE_PITCH_MAX).contains(&p))
}

fn rotations(shifted: &[i64]) -> Vec<Vec<i64>> {
    let mut out = Vec::new();
    for rot in 0..shifted.len() {
        let mut rotated = shifted[rot..].to_vec();
        rotated.extend(shifted[..rot].iter().map(|&p| p + 12));
        rotated.sort_unstable();
        if fits_pitch_range(&rotated) {
            out.push(rotated);
        }
    }
    out
}

pub fn voice_lead(previous: &[i64], candidate: &[i64]) -> Vec<i64> {
    if previous.is_empty() || candidate.is_empty() {
        return candidate.to_vec();
    }
    let mut options = Vec::new();
    for octave in [-12, 0, 12] {
        let shifted: Vec<i64> = candidate.iter().map(|&p| p + octave).collect();
        options.extend(rotations(&shifted));
    }
    if options.is_empty() {
        return candidate.to_vec();
    }
    options
        .into_iter()
        .min_by(|a, b| (movement(previous, a), a).cmp(&(movement(previous, b), b)))
        .unwrap()
}

fn clean_rhythm(rhythm: &str) -> Result<String, HarmonyFailure> {
    let cleaned: String = pystr::strip(rhythm)
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Err(HarmonyFailure::Error(
            "rhythm must not be empty".to_string(),
        ));
    }
    if let Some(invalid) = cleaned
        .chars()
        .find(|ch| !matches!(ch, 'x' | 'X' | '~' | '.'))
    {
        return Err(HarmonyFailure::Error(format!(
            "unsupported rhythm symbol {}; use x, ~, or .",
            pystr::repr_str(&invalid.to_string())
        )));
    }
    Ok(cleaned)
}

fn parse_rhythm_slots(rhythm: Option<&str>) -> Result<Vec<bool>, HarmonyFailure> {
    let Some(raw) = rhythm else {
        return Ok(vec![true]);
    };
    let slots: Vec<bool> = clean_rhythm(raw)?
        .chars()
        .map(|ch| matches!(ch, 'x' | 'X'))
        .collect();
    if !slots.iter().any(|&hit| hit) {
        return Err(HarmonyFailure::Error(
            "rhythm must contain at least one hit (x)".to_string(),
        ));
    }
    Ok(slots)
}

pub fn progression_notes_with_rhythm(
    chords: &[Chord],
    beats_per_chord: f64,
    base_pitch: i64,
    voicing: &str,
    voice_leading: bool,
    rhythm: Option<&str>,
) -> Result<Vec<Note>, HarmonyFailure> {
    let velocity: i64 = 90;
    let gate: f64 = 0.98;
    let start_time: f64 = 0.0;
    if beats_per_chord <= 0.0 {
        return Err(HarmonyFailure::Error(
            "beats_per_chord must be > 0".to_string(),
        ));
    }
    if !(NOTE_VELOCITY_MIN..=NOTE_VELOCITY_MAX).contains(&velocity) {
        return Err(HarmonyFailure::Error(format!(
            "velocity {velocity} is outside [{NOTE_VELOCITY_MIN}, {NOTE_VELOCITY_MAX}]"
        )));
    }
    let slots = parse_rhythm_slots(rhythm)?;
    let slot_beats = beats_per_chord / (slots.len() as f64);

    let mut notes = Vec::new();
    let mut previous: Vec<i64> = Vec::new();
    for (index, chord) in chords.iter().enumerate() {
        let mut pitches = voice_chord(chord, base_pitch, voicing)?;
        if voice_leading {
            pitches = voice_lead(&previous, &pitches);
        }
        previous = pitches.clone();
        let chord_start = start_time + (index as f64) * beats_per_chord;
        for (slot_idx, &hit) in slots.iter().enumerate() {
            if !hit {
                continue;
            }
            let hit_start = chord_start + (slot_idx as f64) * slot_beats;
            for &pitch in &pitches {
                let mut note = Map::new();
                note.insert("pitch".to_string(), json!(pitch));
                note.insert("start_time".to_string(), json!(round6(hit_start)));
                note.insert("duration".to_string(), json!(round6(slot_beats * gate)));
                note.insert("velocity".to_string(), json!(velocity));
                note.insert("mute".to_string(), json!(false));
                notes.push(note);
            }
        }
    }
    Ok(notes)
}

pub fn progression_notes(
    chords: &[Chord],
    beats_per_chord: f64,
    base_pitch: i64,
    voicing: &str,
    voice_leading: bool,
) -> Result<Vec<Note>, HarmonyFailure> {
    progression_notes_with_rhythm(
        chords,
        beats_per_chord,
        base_pitch,
        voicing,
        voice_leading,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcs(sym: &str) -> Vec<i64> {
        parse_chord_symbol(sym).unwrap().pitch_classes()
    }

    #[test]
    fn parses_chords_and_roman_progressions() {
        assert_eq!(pcs("Cmaj7"), vec![0, 4, 7, 11]);
        assert_eq!(pcs("F#m7b5"), vec![6, 9, 0, 4]);
        assert_eq!(pcs("Bb13#11"), vec![10, 2, 5, 8, 0, 4, 7]);
        assert_eq!(pcs("Cadd9"), vec![0, 4, 7, 2]);
        assert_eq!(pcs("Cmaj7no5"), vec![0, 4, 11]);

        let dm7_g = parse_chord_symbol("Dm7/G").unwrap();
        assert_eq!(dm7_g.bass, Some(7));

        let k = parse_key("F minor").unwrap();
        let chords = parse_progression("i-VI-III-VII", Some(&k)).unwrap();
        assert_eq!(
            chords.iter().map(|c| c.root).collect::<Vec<_>>(),
            vec![5, 1, 8, 3]
        );
    }

    #[test]
    fn voicings_and_voice_leading_match_python() {
        let cmaj7 = parse_chord_symbol("Cmaj7").unwrap();
        assert_eq!(
            voice_chord(&cmaj7, 60, "close").unwrap(),
            vec![60, 64, 67, 71]
        );
        assert_eq!(
            voice_chord(&cmaj7, 60, "drop2").unwrap(),
            vec![55, 60, 64, 71]
        );
        assert_eq!(
            voice_chord(&cmaj7, 60, "drop3").unwrap(),
            vec![52, 60, 67, 71]
        );
        assert_eq!(
            voice_chord(&cmaj7, 60, "rootless").unwrap(),
            vec![64, 67, 71]
        );
        assert_eq!(voice_chord(&cmaj7, 60, "shell").unwrap(), vec![60, 64, 71]);
        assert_eq!(voice_lead(&[60, 64, 67], &[65, 69, 72]), vec![60, 65, 69]);
    }
}
