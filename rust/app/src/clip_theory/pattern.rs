//! Mini-notation pattern compiler for note entry, as in `src/ableton_cli/pattern_notation.py`.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remix::music_theory::{bjorklund, rotate_pattern};
use crate::remix::pyrand::{PyRandom, round6};

const OCTAVE_OFFSET: i64 = 2; // Ableton convention: C3 == MIDI 60.
/// Deeper nesting would overflow the stack; the original handles it (up to its RecursionError).
pub const MAX_NATIVE_NESTING: usize = 100;
/// Larger repeats are copied eagerly; the original handles them (up to its MemoryError).
pub const MAX_NATIVE_REPEAT: i64 = 1 << 16;

#[derive(Clone, Debug, PartialEq)]
pub enum PatternNode {
    Rest,
    Note {
        pitch: i64,
        velocity: Option<i64>,
    },
    Chord(Vec<PatternNode>),
    Repeat {
        node: Box<PatternNode>,
        count: i64,
    },
    Sequence(Vec<PatternNode>),
    Alternation(Vec<PatternNode>),
    Euclidean {
        node: Box<PatternNode>,
        pulses: i64,
        steps: i64,
        rotation: i64,
    },
    Chance {
        node: Box<PatternNode>,
        probability: f64,
    },
}

#[derive(Debug)]
enum ParseError {
    Syntax { message: String, column: usize },
    Fallback,
}

fn note_letter_pitch_class(ch: char) -> Option<i64> {
    match ch.to_ascii_lowercase() {
        'c' => Some(0),
        'd' => Some(2),
        'e' => Some(4),
        'f' => Some(5),
        'g' => Some(7),
        'a' => Some(9),
        'b' => Some(11),
        _ => None,
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            pos: 0,
            depth: 0,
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

    fn slice_string(&self, start: usize, end: usize) -> String {
        self.chars[start..end].iter().collect()
    }

    fn parse(&mut self) -> Result<PatternNode, ParseError> {
        self.skip_ws();
        let mut steps = Vec::new();
        while self.pos < self.chars.len() {
            steps.push(self.parse_step()?);
            self.skip_ws();
        }
        if steps.is_empty() {
            return Err(ParseError::Syntax {
                message: "pattern must contain at least one step".to_string(),
                column: 1,
            });
        }
        Ok(PatternNode::Sequence(steps))
    }

    fn parse_step(&mut self) -> Result<PatternNode, ParseError> {
        let mut node = self.parse_element()?;
        while let Some(ch @ ('*' | '(' | '?')) = self.peek() {
            node = match ch {
                '*' => self.parse_repeat_suffix(node)?,
                '(' => self.parse_euclidean_suffix(node)?,
                '?' => self.parse_chance_suffix(node)?,
                _ => unreachable!(),
            };
        }
        Ok(node)
    }

    fn parse_repeat_suffix(&mut self, node: PatternNode) -> Result<PatternNode, ParseError> {
        self.pos += 1;
        let column = self.pos + 1;
        let count = self.parse_int()?;
        if count < 1 {
            return Err(ParseError::Syntax {
                message: format!("repeat count must be >= 1, got {count}"),
                column,
            });
        }
        if count > MAX_NATIVE_REPEAT {
            return Err(ParseError::Fallback);
        }
        Ok(PatternNode::Repeat {
            node: Box::new(node),
            count,
        })
    }

    fn parse_euclidean_suffix(&mut self, node: PatternNode) -> Result<PatternNode, ParseError> {
        let column = self.pos + 1;
        self.pos += 1;
        self.skip_ws();
        let pulses = self.parse_int()?;
        self.consume_comma(column)?;
        let steps = self.parse_int()?;
        let mut rotation = 0;
        self.skip_ws();
        if self.peek() == Some(',') {
            self.pos += 1;
            self.skip_ws();
            rotation = self.parse_int()?;
            self.skip_ws();
        }
        if self.peek() != Some(')') {
            return Err(ParseError::Syntax {
                message: "expected ')' in euclidean modifier".to_string(),
                column: self.pos + 1,
            });
        }
        self.pos += 1;
        if steps < 1 {
            return Err(ParseError::Syntax {
                message: format!("euclidean steps must be >= 1, got {steps}"),
                column,
            });
        }
        if !(0..=steps).contains(&pulses) {
            return Err(ParseError::Syntax {
                message: format!("euclidean pulses must be in [0, {steps}], got {pulses}"),
                column,
            });
        }
        Ok(PatternNode::Euclidean {
            node: Box::new(node),
            pulses,
            steps,
            rotation,
        })
    }

    fn consume_comma(&mut self, column: usize) -> Result<(), ParseError> {
        self.skip_ws();
        if self.peek() != Some(',') {
            return Err(ParseError::Syntax {
                message: "expected ',' in euclidean modifier".to_string(),
                column,
            });
        }
        self.pos += 1;
        self.skip_ws();
        Ok(())
    }

    fn parse_chance_suffix(&mut self, node: PatternNode) -> Result<PatternNode, ParseError> {
        self.pos += 1;
        let column = self.pos + 1;
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' {
                self.pos += 1;
            } else if !c.is_ascii() && c.is_numeric() {
                return Err(ParseError::Fallback);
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
        let raw = self.slice_string(start, self.pos);
        let Ok(probability) = raw.parse::<f64>() else {
            return Err(ParseError::Syntax {
                message: "invalid probability value".to_string(),
                column,
            });
        };
        if !probability.is_finite() {
            return Err(ParseError::Fallback);
        }
        if !(0.0..=1.0).contains(&probability) {
            return Err(ParseError::Syntax {
                message: format!(
                    "probability must be in [0.0, 1.0], got {}",
                    pystr::format_py_float(probability)
                ),
                column,
            });
        }
        Ok(PatternNode::Chance {
            node: Box::new(node),
            probability,
        })
    }

    fn parse_element(&mut self) -> Result<PatternNode, ParseError> {
        let column = self.pos + 1;
        let Some(ch) = self.peek() else {
            return Err(ParseError::Syntax {
                message: "unexpected end of pattern".to_string(),
                column,
            });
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
    ) -> Result<Vec<PatternNode>, ParseError> {
        if self.depth >= MAX_NATIVE_NESTING {
            return Err(ParseError::Fallback);
        }
        self.depth += 1;
        let opener = self.chars[self.pos];
        self.pos += 1;
        self.skip_ws();
        let mut steps = Vec::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err(ParseError::Syntax {
                    message: format!("unclosed '{opener}'"),
                    column,
                });
            };
            if ch == closing {
                self.pos += 1;
                break;
            }
            steps.push(self.parse_step()?);
            self.skip_ws();
        }
        if steps.is_empty() {
            return Err(ParseError::Syntax {
                message: format!("empty {label} '{opener}{closing}'"),
                column,
            });
        }
        self.depth -= 1;
        Ok(steps)
    }

    fn parse_chord(&mut self) -> Result<PatternNode, ParseError> {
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

    fn parse_note(&mut self) -> Result<PatternNode, ParseError> {
        let pitch = self.parse_pitch()?;
        let mut velocity = None;
        if self.peek() == Some('@') {
            self.pos += 1;
            let column = self.pos + 1;
            let vel = self.parse_int()?;
            if !(0..=127).contains(&vel) {
                return Err(ParseError::Syntax {
                    message: format!("velocity out of range: {vel}"),
                    column,
                });
            }
            velocity = Some(vel);
        }
        Ok(PatternNode::Note { pitch, velocity })
    }

    fn parse_pitch(&mut self) -> Result<i64, ParseError> {
        let column = self.pos + 1;
        let Some(ch) = self.peek() else {
            return Err(ParseError::Syntax {
                message: "expected a pitch".to_string(),
                column,
            });
        };
        if ch.is_ascii_digit() {
            let number = self.parse_int()?;
            if !(0..=127).contains(&number) {
                return Err(ParseError::Syntax {
                    message: format!("MIDI pitch out of range: {number}"),
                    column,
                });
            }
            return Ok(number);
        }
        if !ch.is_ascii() && ch.is_numeric() {
            return Err(ParseError::Fallback);
        }
        self.parse_note_name()
    }

    fn parse_note_name(&mut self) -> Result<i64, ParseError> {
        let start = self.pos;
        let column = self.pos + 1;
        let Some(ch) = self.peek() else {
            return Err(ParseError::Syntax {
                message: format!("invalid pitch at column {column}"),
                column,
            });
        };
        let Some(mut pitch_class) = note_letter_pitch_class(ch) else {
            return Err(ParseError::Syntax {
                message: format!("invalid pitch at column {column}"),
                column,
            });
        };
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
            } else if !c.is_ascii() && c.is_numeric() {
                return Err(ParseError::Fallback);
            } else {
                break;
            }
        }
        if self.pos == octave_start {
            return Err(ParseError::Syntax {
                message: format!("missing octave at column {column}"),
                column,
            });
        }
        let octave_str = self.slice_string(octave_start, self.pos);
        let Ok(octave) = octave_str.parse::<i64>() else {
            return Err(ParseError::Fallback);
        };
        let midi = octave
            .checked_add(OCTAVE_OFFSET)
            .and_then(|shifted| shifted.checked_mul(12))
            .and_then(|base| base.checked_add(pitch_class))
            .filter(|midi| (0..=127).contains(midi));
        let Some(midi) = midi else {
            let raw = self.slice_string(start, self.pos);
            return Err(ParseError::Syntax {
                message: format!("pitch out of MIDI range: {}", pystr::repr_str(&raw)),
                column,
            });
        };
        Ok(midi)
    }

    fn parse_int(&mut self) -> Result<i64, ParseError> {
        let start = self.pos;
        let column = self.pos + 1;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else if !c.is_ascii() && c.is_numeric() {
                return Err(ParseError::Fallback);
            } else {
                break;
            }
        }
        if self.pos == digits_start {
            return Err(ParseError::Syntax {
                message: format!("expected an integer at column {column}"),
                column,
            });
        }
        self.slice_string(start, self.pos)
            .parse::<i64>()
            .map_err(|_| ParseError::Fallback)
    }
}

pub fn default_rng(seed: Option<i64>) -> PyRandom {
    match seed {
        Some(s) => PyRandom::seed_i64(s),
        None => {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);
            PyRandom::seed_i64(nanos ^ i64::from(std::process::id()))
        }
    }
}

fn compile_note(
    pitch: i64,
    velocity: Option<i64>,
    start: f64,
    length: f64,
    default_velocity: i64,
    gate: f64,
) -> Value {
    json!({
        "pitch": pitch,
        "start_time": round6(start),
        "duration": round6(length * gate),
        "velocity": velocity.unwrap_or(default_velocity),
        "mute": false,
    })
}

fn compile_sequence(
    steps: &[PatternNode],
    start: f64,
    step_length: f64,
    default_velocity: i64,
    gate: f64,
    cycle_index: usize,
    rng: &mut PyRandom,
) -> Result<Vec<Value>, String> {
    let mut events = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        events.extend(compile_node(
            step,
            start + (index as f64) * step_length,
            step_length,
            default_velocity,
            gate,
            cycle_index,
            rng,
        )?);
    }
    Ok(events)
}

fn compile_node(
    node: &PatternNode,
    start: f64,
    length: f64,
    default_velocity: i64,
    gate: f64,
    cycle_index: usize,
    rng: &mut PyRandom,
) -> Result<Vec<Value>, String> {
    match node {
        PatternNode::Rest => Ok(Vec::new()),
        PatternNode::Note { pitch, velocity } => Ok(vec![compile_note(
            *pitch,
            *velocity,
            start,
            length,
            default_velocity,
            gate,
        )]),
        PatternNode::Chord(notes) => {
            let mut events = Vec::new();
            for n in notes {
                events.extend(compile_node(
                    n,
                    start,
                    length,
                    default_velocity,
                    gate,
                    cycle_index,
                    rng,
                )?);
            }
            Ok(events)
        }
        PatternNode::Repeat { node, count } => {
            let steps = vec![(**node).clone(); *count as usize];
            compile_sequence(
                &steps,
                start,
                length / (*count as f64),
                default_velocity,
                gate,
                cycle_index,
                rng,
            )
        }
        PatternNode::Sequence(steps) => compile_sequence(
            steps,
            start,
            length / (steps.len() as f64),
            default_velocity,
            gate,
            cycle_index,
            rng,
        ),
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
            )
        }
        PatternNode::Euclidean {
            node,
            pulses,
            steps,
            rotation,
        } => {
            let pattern = bjorklund(*steps as usize, *pulses as usize)?;
            let hits = rotate_pattern(&pattern, *rotation as isize);
            let nodes: Vec<PatternNode> = hits
                .into_iter()
                .map(|hit| {
                    if hit {
                        (**node).clone()
                    } else {
                        PatternNode::Rest
                    }
                })
                .collect();
            compile_sequence(
                &nodes,
                start,
                length / (*steps as f64),
                default_velocity,
                gate,
                cycle_index,
                rng,
            )
        }
        PatternNode::Chance { node, probability } => {
            if rng.random() >= *probability {
                return Ok(Vec::new());
            }
            compile_node(
                node,
                start,
                length,
                default_velocity,
                gate,
                cycle_index,
                rng,
            )
        }
    }
}

pub fn compile_pattern(
    node: &PatternNode,
    pattern_length: f64,
    default_velocity: i64,
    gate: f64,
    cycles: i64,
    seed: Option<i64>,
) -> Result<Vec<Value>, String> {
    if pattern_length <= 0.0 {
        return Err("pattern_length must be > 0".to_string());
    }
    if !(gate > 0.0 && gate <= 1.0) {
        return Err("gate must be in (0.0, 1.0]".to_string());
    }
    if cycles < 1 {
        return Err("cycles must be >= 1".to_string());
    }
    let mut rng = default_rng(seed);
    let cycle_length = pattern_length / (cycles as f64);
    let mut events = Vec::new();
    for cycle_index in 0..(cycles as usize) {
        events.extend(compile_node(
            node,
            (cycle_index as f64) * cycle_length,
            cycle_length,
            default_velocity,
            gate,
            cycle_index,
            &mut rng,
        )?);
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

/// Parses and compiles `--pattern` mini-notation into MIDI note JSON objects, matching
/// `_validation.parse_pattern_notes`.
pub fn parse_pattern_notes(
    pattern: &str,
    pattern_length: f64,
    velocity: i64,
    gate: f64,
    cycles: i64,
    seed: Option<i64>,
) -> Result<Vec<Value>, Stop> {
    let node = match Parser::new(pattern).parse() {
        Ok(node) => node,
        Err(ParseError::Syntax { message, column }) => {
            return Err(AppError::invalid_argument(
                format!("pattern is invalid at column {column}: {message}"),
                "See docs/pattern-notation.md for the mini-notation grammar.",
            )
            .into());
        }
        Err(ParseError::Fallback) => return Err(Stop::Fallback),
    };
    compile_pattern(&node, pattern_length, velocity, gate, cycles, seed).map_err(|msg| {
        AppError::invalid_argument(
            msg,
            "Use --pattern-length > 0, --cycles >= 1, and --gate in (0.0, 1.0].",
        )
        .into()
    })
}

/// Strips `note_id` from remote `get_clip_notes` items so they can be sent to `replace_clip_notes`.
pub fn notes_without_ids(notes: &[Value]) -> Vec<Map<String, Value>> {
    notes
        .iter()
        .filter_map(|v| v.as_object())
        .map(|obj| {
            let mut copy = obj.clone();
            copy.remove("note_id");
            copy
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_patterns_go_to_the_original_or_fail_cleanly() {
        let nested = format!("{}c3{}", "[".repeat(5000), "]".repeat(5000));
        assert!(matches!(
            parse_pattern_notes(&nested, 4.0, 100, 1.0, 1, None),
            Err(Stop::Fallback)
        ));
        assert!(matches!(
            parse_pattern_notes("c3*100000000000", 4.0, 100, 1.0, 1, None),
            Err(Stop::Fallback)
        ));
        match parse_pattern_notes("c9223372036854775806", 4.0, 100, 1.0, 1, None) {
            Err(Stop::Error(e)) => assert!(e.message.contains("pitch out of MIDI range")),
            _ => panic!("expected an out-of-range error"),
        }
    }

    #[test]
    fn compiles_example_360_pattern_and_chords() {
        let notes = parse_pattern_notes("c3 ~ [e3 g3] c4*2", 4.0, 100, 1.0, 1, None)
            .ok()
            .unwrap();
        assert_eq!(notes.len(), 5);
        assert_eq!(notes[0]["pitch"], 60);
        assert_eq!(notes[0]["start_time"], 0.0);
        assert_eq!(notes[0]["duration"], 1.0);
        assert_eq!(notes[1]["pitch"], 64);
        assert_eq!(notes[1]["start_time"], 2.0);
        assert_eq!(notes[1]["duration"], 0.5);
        assert_eq!(notes[2]["pitch"], 67);
        assert_eq!(notes[2]["start_time"], 2.5);
        assert_eq!(notes[3]["pitch"], 72);
        assert_eq!(notes[3]["start_time"], 3.0);
        assert_eq!(notes[4]["pitch"], 72);
        assert_eq!(notes[4]["start_time"], 3.5);
    }

    #[test]
    fn compiles_alternation_euclidean_and_seeded_chance() {
        let alt = parse_pattern_notes("<c3 e3 g3>", 6.0, 90, 0.5, 3, None)
            .ok()
            .unwrap();
        assert_eq!(
            alt.iter()
                .map(|n| n["pitch"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            vec![60, 64, 67]
        );
        assert_eq!(alt[1]["start_time"], 2.0);
        assert_eq!(alt[1]["duration"], 1.0);

        let euc = parse_pattern_notes("36@110(3,8,1)", 4.0, 100, 1.0, 1, None)
            .ok()
            .unwrap();
        assert_eq!(euc.len(), 3);
        assert!(euc.iter().all(|n| n["velocity"] == 110));

        let a = parse_pattern_notes("c3?0.5 d3? e3?0.5", 3.0, 100, 1.0, 1, Some(42))
            .ok()
            .unwrap();
        let b = parse_pattern_notes("c3?0.5 d3? e3?0.5", 3.0, 100, 1.0, 1, Some(42))
            .ok()
            .unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn rejects_syntax_and_compile_errors_with_exact_messages() {
        match parse_pattern_notes("   ", 4.0, 100, 1.0, 1, None) {
            Err(Stop::Error(e)) => {
                assert_eq!(
                    e.message,
                    "pattern is invalid at column 1: pattern must contain at least one step"
                );
            }
            _ => panic!("expected syntax error"),
        }
        match parse_pattern_notes("c3(9,8)", 4.0, 100, 1.0, 1, None) {
            Err(Stop::Error(e)) => {
                assert!(
                    e.message
                        .contains("euclidean pulses must be in [0, 8], got 9")
                );
            }
            _ => panic!("expected euclidean error"),
        }
        match parse_pattern_notes("c3", 0.0, 100, 1.0, 1, None) {
            Err(Stop::Error(e)) => assert_eq!(e.message, "pattern_length must be > 0"),
            _ => panic!("expected compile error"),
        }
    }
}
