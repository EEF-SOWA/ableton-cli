//! CLI parsing and execution for `clip chords set`, `clip melody set`, and
//! `clip notes {import-midi, export-midi, groove extract, transpose-in-scale, arpeggiate, euclidean, ratchet, retrograde, apply-groove, analyze}`.

use std::collections::BTreeMap;
use std::fs;
use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::audio_engine::groove::{BEATS_PER_BAR, extract_groove};
use crate::clip_cmds::notes::{
    NoteFilterOpts, apply_filter_opt, build_note_wire, validate_transform_filters,
};
use crate::clip_cmds::{
    parse_mixed_args, parse_track_clip_from_pos, repr_arg, require_int_in_range, take_val,
    validate_track_and_clip,
};
use crate::commands::Executed;
use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;
use crate::remix::harmony::{
    Chord, HarmonyFailure, parse_key, parse_progression, voice_chord, voice_lead,
};
use crate::remix::music_theory::{
    ALL_SCALE_NAMES, NOTE_PITCH_MAX, NOTE_PITCH_MIN, NOTE_VELOCITY_MAX, NOTE_VELOCITY_MIN,
    arpeggiate, euclidean_notes, parse_grid_to_beats, ratchet_notes, retrograde_notes,
    transpose_in_scale,
};
use crate::remix::pyrand::round6;
use crate::remote::{
    call, executed, internal_error, parse_int_arg, parse_signed_float_arg, require_float_in_range,
    require_non_empty_string,
};
use crate::runtime::{Runtime, execute_command};

use super::chord_analysis::{DEFAULT_WINDOW_BEATS, analyze_notes, format_chord_analysis_human};
use super::groove_apply::{apply_groove_default_bar, load_groove_profile};
use super::midi::{TICKS_PER_QUARTER, export_midi, parse_midi_file};
use super::pattern::{default_rng, notes_without_ids};

pub enum ClipTheoryCmd {
    ChordsSet {
        track: i64,
        clip: i64,
        progression: String,
        key: Option<String>,
        voicing: String,
        bars_per_chord: f64,
        rhythm: Option<String>,
        base_pitch: i64,
        velocity: i64,
        gate: f64,
        mode: String,
    },
    MelodySet {
        track: i64,
        clip: i64,
        text: Option<String>,
        file: Option<String>,
        notation: String,
        velocity: i64,
        gate: f64,
        mode: String,
    },
}

pub enum NotesTheoryCmd {
    ImportMidi {
        track: i64,
        clip: i64,
        file: String,
        midi_track: Option<i64>,
        mode: String,
    },
    ExportMidi {
        track: i64,
        clip: i64,
        out: String,
        bpm: Option<f64>,
    },
    GrooveExtract {
        track: i64,
        clip: i64,
        grid: String,
        out: Option<String>,
    },
    TransposeInScale {
        track: i64,
        clip: i64,
        root: String,
        scale: String,
        degrees: i64,
        filters: NoteFilterOpts,
    },
    Arpeggiate {
        track: i64,
        clip: i64,
        mode: String,
        rate: String,
        gate: f64,
        filters: NoteFilterOpts,
        seed: Option<i64>,
    },
    Euclidean {
        track: i64,
        clip: i64,
        pitch: i64,
        steps: i64,
        pulses: i64,
        rotate: i64,
        length: f64,
        velocity: i64,
        mode: String,
    },
    Ratchet {
        track: i64,
        clip: i64,
        division: i64,
        probability: f64,
        filters: NoteFilterOpts,
        seed: Option<i64>,
    },
    Retrograde {
        track: i64,
        clip: i64,
        loop_length: f64,
        filters: NoteFilterOpts,
    },
    ApplyGroove {
        track: i64,
        clip: i64,
        groove_file: String,
        timing_amount: f64,
        velocity_amount: f64,
        filters: NoteFilterOpts,
    },
    Analyze {
        track: i64,
        clip: i64,
        key: Option<String>,
        window_beats: f64,
        filters: NoteFilterOpts,
    },
}

fn empty_filters() -> NoteFilterOpts {
    NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    }
}

pub fn parse_chords_set(rest: &[String]) -> Option<ClipTheoryCmd> {
    let mut progression: Option<String> = None;
    let mut key: Option<String> = None;
    let mut voicing: Option<String> = None;
    let mut bars_per_chord: Option<f64> = None;
    let mut rhythm: Option<String> = None;
    let mut base_pitch: Option<i64> = None;
    let mut velocity: Option<i64> = None;
    let mut gate: Option<f64> = None;
    let mut mode: Option<String> = None;

    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--progression" if progression.is_none() => {
            progression = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--key" if key.is_none() => {
            key = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--voicing" if voicing.is_none() => {
            voicing = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--bars-per-chord" if bars_per_chord.is_none() => {
            bars_per_chord = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--rhythm" if rhythm.is_none() => {
            rhythm = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--base-pitch" if base_pitch.is_none() => {
            base_pitch = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--velocity" if velocity.is_none() => {
            velocity = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--gate" if gate.is_none() => {
            gate = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--mode" if mode.is_none() => {
            mode = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(ClipTheoryCmd::ChordsSet {
        track,
        clip,
        progression: progression?,
        key,
        voicing: voicing.unwrap_or_else(|| "close".to_string()),
        bars_per_chord: bars_per_chord.unwrap_or(1.0),
        rhythm,
        base_pitch: base_pitch.unwrap_or(60),
        velocity: velocity.unwrap_or(90),
        gate: gate.unwrap_or(0.98),
        mode: mode.unwrap_or_else(|| "replace".to_string()),
    })
}

pub fn parse_melody_set(rest: &[String]) -> Option<ClipTheoryCmd> {
    let mut text: Option<String> = None;
    let mut file: Option<String> = None;
    let mut notation: Option<String> = None;
    let mut velocity: Option<i64> = None;
    let mut gate: Option<f64> = None;
    let mut mode: Option<String> = None;

    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--text" if text.is_none() => {
            text = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--file" if file.is_none() => {
            file = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--notation" if notation.is_none() => {
            notation = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--velocity" if velocity.is_none() => {
            velocity = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--gate" if gate.is_none() => {
            gate = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--mode" if mode.is_none() => {
            mode = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(ClipTheoryCmd::MelodySet {
        track,
        clip,
        text,
        file,
        notation: notation.unwrap_or_else(|| "compact".to_string()),
        velocity: velocity.unwrap_or(100),
        gate: gate.unwrap_or(1.0),
        mode: mode.unwrap_or_else(|| "replace".to_string()),
    })
}

pub fn parse_notes_theory(sub: &str, rest: &[String]) -> Option<NotesTheoryCmd> {
    match sub {
        "import-midi" => parse_import_midi(rest),
        "export-midi" => parse_export_midi(rest),
        "groove" => {
            let (act, tail) = rest.split_first()?;
            if act == "extract" {
                parse_groove_extract(tail)
            } else {
                None
            }
        }
        "transpose-in-scale" => parse_transpose_in_scale(rest),
        "arpeggiate" => parse_arpeggiate(rest),
        "euclidean" => parse_euclidean(rest),
        "ratchet" => parse_ratchet(rest),
        "retrograde" => parse_retrograde(rest),
        "apply-groove" => parse_apply_groove(rest),
        "analyze" => parse_analyze(rest),
        _ => None,
    }
}

fn parse_import_midi(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut file: Option<String> = None;
    let mut midi_track: Option<i64> = None;
    let mut mode: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--file" if file.is_none() => {
            file = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--midi-track" if midi_track.is_none() => {
            midi_track = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--mode" if mode.is_none() => {
            mode = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::ImportMidi {
        track,
        clip,
        file: file?,
        midi_track,
        mode: mode.unwrap_or_else(|| "add".to_string()),
    })
}

fn parse_export_midi(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut out: Option<String> = None;
    let mut bpm: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--out" if out.is_none() => {
            out = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--bpm" if bpm.is_none() => {
            bpm = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::ExportMidi {
        track,
        clip,
        out: out?,
        bpm,
    })
}

fn parse_groove_extract(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut grid: Option<String> = None;
    let mut out: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--grid" if grid.is_none() => {
            grid = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--out" if out.is_none() => {
            out = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::GrooveExtract {
        track,
        clip,
        grid: grid.unwrap_or_else(|| "1/16".to_string()),
        out,
    })
}

fn parse_transpose_in_scale(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut root: Option<String> = None;
    let mut scale: Option<String> = None;
    let mut degrees: Option<i64> = None;
    let mut filters = empty_filters();
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--root" if root.is_none() => {
                root = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--scale" if scale.is_none() => {
                scale = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--degrees" if degrees.is_none() => {
                degrees = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::TransposeInScale {
        track,
        clip,
        root: root?,
        scale: scale?,
        degrees: degrees?,
        filters,
    })
}

fn parse_arpeggiate(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut mode: Option<String> = None;
    let mut rate: Option<String> = None;
    let mut gate: Option<f64> = None;
    let mut seed: Option<i64> = None;
    let mut filters = empty_filters();
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--mode" if mode.is_none() => {
                mode = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--rate" if rate.is_none() => {
                rate = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--gate" if gate.is_none() => {
                gate = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--seed" if seed.is_none() => {
                seed = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::Arpeggiate {
        track,
        clip,
        mode: mode.unwrap_or_else(|| "up".to_string()),
        rate: rate.unwrap_or_else(|| "1/16".to_string()),
        gate: gate.unwrap_or(0.9),
        filters,
        seed,
    })
}

fn parse_euclidean(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut pitch: Option<i64> = None;
    let mut steps: Option<i64> = None;
    let mut pulses: Option<i64> = None;
    let mut rotate: Option<i64> = None;
    let mut length: Option<f64> = None;
    let mut velocity: Option<i64> = None;
    let mut mode: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--pitch" if pitch.is_none() => {
            pitch = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--steps" if steps.is_none() => {
            steps = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--pulses" if pulses.is_none() => {
            pulses = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--rotate" if rotate.is_none() => {
            rotate = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--length" if length.is_none() => {
            length = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--velocity" if velocity.is_none() => {
            velocity = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--mode" if mode.is_none() => {
            mode = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::Euclidean {
        track,
        clip,
        pitch: pitch?,
        steps: steps?,
        pulses: pulses?,
        rotate: rotate.unwrap_or(0),
        length: length?,
        velocity: velocity.unwrap_or(100),
        mode: mode.unwrap_or_else(|| "replace".to_string()),
    })
}

fn parse_ratchet(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut division: Option<i64> = None;
    let mut probability: Option<f64> = None;
    let mut seed: Option<i64> = None;
    let mut filters = empty_filters();
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--division" if division.is_none() => {
                division = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            "--probability" if probability.is_none() => {
                probability = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--seed" if seed.is_none() => {
                seed = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::Ratchet {
        track,
        clip,
        division: division?,
        probability: probability.unwrap_or(1.0),
        filters,
        seed,
    })
}

fn parse_retrograde(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut loop_length: Option<f64> = None;
    let mut filters = empty_filters();
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--loop-length" if loop_length.is_none() => {
                loop_length = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::Retrograde {
        track,
        clip,
        loop_length: loop_length?,
        filters,
    })
}

fn parse_apply_groove(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut groove_file: Option<String> = None;
    let mut timing_amount: Option<f64> = None;
    let mut velocity_amount: Option<f64> = None;
    let mut filters = empty_filters();
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--groove-file" if groove_file.is_none() => {
                groove_file = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--timing-amount" if timing_amount.is_none() => {
                timing_amount = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--velocity-amount" if velocity_amount.is_none() => {
                velocity_amount = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::ApplyGroove {
        track,
        clip,
        groove_file: groove_file?,
        timing_amount: timing_amount.unwrap_or(1.0),
        velocity_amount: velocity_amount.unwrap_or(0.0),
        filters,
    })
}

fn parse_analyze(rest: &[String]) -> Option<NotesTheoryCmd> {
    let mut key: Option<String> = None;
    let mut window_beats: Option<f64> = None;
    let mut filters = empty_filters();
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--key" if key.is_none() => {
                key = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--window-beats" if window_beats.is_none() => {
                window_beats = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesTheoryCmd::Analyze {
        track,
        clip,
        key,
        window_beats: window_beats.unwrap_or(DEFAULT_WINDOW_BEATS),
        filters,
    })
}

fn validate_composition_mode(mode: &str) -> Result<String, Stop> {
    if !mode.is_ascii() {
        return Err(Stop::Fallback);
    }
    let parsed =
        require_non_empty_string("mode", mode, "Use --mode replace or add.")?.to_ascii_lowercase();
    if !matches!(parsed.as_str(), "replace" | "add") {
        return Err(AppError::invalid_argument(
            format!("mode must be replace or add, got {}", pystr::repr_str(mode)),
            "Use --mode replace or add.",
        )
        .into());
    }
    Ok(parsed)
}

fn parse_rhythm_slots(rhythm: Option<&str>) -> Result<Vec<bool>, Result<String, Stop>> {
    let Some(raw) = rhythm else {
        return Ok(vec![true]);
    };
    let stripped = pystr::strip(raw);
    let cleaned: String = stripped
        .chars()
        .filter(|c| !(c.is_whitespace() || ('\x1c'..='\x1f').contains(c)))
        .collect();
    if cleaned.is_empty() {
        return Err(Ok("rhythm must not be empty".to_string()));
    }
    if let Some(bad) = cleaned
        .chars()
        .find(|&ch| !matches!(ch, 'x' | 'X' | '~' | '.'))
    {
        let Ok(shown) = repr_arg(&bad.to_string()) else {
            return Err(Err(Stop::Fallback));
        };
        return Err(Ok(format!(
            "unsupported rhythm symbol {shown}; use x, ~, or ."
        )));
    }
    let slots: Vec<bool> = cleaned.chars().map(|ch| matches!(ch, 'x' | 'X')).collect();
    if !slots.iter().any(|&hit| hit) {
        return Err(Ok("rhythm must contain at least one hit (x)".to_string()));
    }
    Ok(slots)
}

#[allow(clippy::too_many_arguments)]
fn build_chord_notes(
    progression: &str,
    key: Option<&str>,
    bars_per_chord: f64,
    base_pitch: i64,
    voicing: &str,
    velocity: i64,
    gate: f64,
    rhythm: Option<&str>,
) -> Result<(Vec<Chord>, Vec<Value>), Stop> {
    let harmony_err = |msg: String| {
        Stop::Error(Box::new(AppError::invalid_argument(
            msg,
            "Check --progression, --key, --voicing, and --rhythm.",
        )))
    };
    let map_harmony = |fail: HarmonyFailure| match fail {
        HarmonyFailure::Error(msg) => harmony_err(msg),
        HarmonyFailure::Fallback => Stop::Fallback,
    };

    let parsed_key = match key {
        None => None,
        Some(k) => Some(parse_key(k).map_err(map_harmony)?),
    };
    let chords = parse_progression(progression, parsed_key.as_ref()).map_err(map_harmony)?;
    let beats_per_chord = bars_per_chord * 4.0;
    if beats_per_chord <= 0.0 {
        return Err(harmony_err("beats_per_chord must be > 0".to_string()));
    }
    if !(gate > 0.0 && gate <= 1.0) {
        return Err(harmony_err("gate must be in (0.0, 1.0]".to_string()));
    }
    if !(NOTE_VELOCITY_MIN..=NOTE_VELOCITY_MAX).contains(&velocity) {
        return Err(harmony_err(format!(
            "velocity {velocity} is outside [{NOTE_VELOCITY_MIN}, {NOTE_VELOCITY_MAX}]"
        )));
    }
    let slots = match parse_rhythm_slots(rhythm) {
        Ok(s) => s,
        Err(Ok(msg)) => return Err(harmony_err(msg)),
        Err(Err(stop)) => return Err(stop),
    };
    let slot_beats = beats_per_chord / (slots.len() as f64);

    let mut notes = Vec::new();
    let mut previous: Vec<i64> = Vec::new();
    for (index, chord) in chords.iter().enumerate() {
        let mut pitches = voice_chord(chord, base_pitch, voicing).map_err(map_harmony)?;
        pitches = voice_lead(&previous, &pitches);
        previous = pitches.clone();
        let chord_start = (index as f64) * beats_per_chord;
        for (slot_idx, &hit) in slots.iter().enumerate() {
            if !hit {
                continue;
            }
            let hit_start = chord_start + (slot_idx as f64) * slot_beats;
            for &pitch in &pitches {
                notes.push(json!({
                    "pitch": pitch,
                    "start_time": round6(hit_start),
                    "duration": round6(slot_beats * gate),
                    "velocity": velocity,
                    "mute": false,
                }));
            }
        }
    }
    Ok((chords, notes))
}

fn pitch_class(ch: char) -> Option<i64> {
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

fn melody_err(msg: impl Into<String>) -> Stop {
    AppError::invalid_argument(msg, "Check melody syntax and --notation (compact|abc).").into()
}

fn compact_duration(denom: Option<&str>, has_dot: bool) -> Result<f64, Stop> {
    let beats = match denom {
        Some(d) => {
            let val = d.parse::<i64>().map_err(|_| Stop::Fallback)?;
            if val <= 0 {
                return Err(melody_err("duration denominator must be > 0"));
            }
            4.0 / (val as f64)
        }
        None => 1.0,
    };
    Ok(beats * if has_dot { 1.5 } else { 1.0 })
}

fn parse_compact_rest(tok: &str) -> Option<Result<f64, Stop>> {
    let rest = tok.strip_prefix(['r', '~'])?;
    if rest.is_empty() {
        return Some(compact_duration(None, false));
    }
    let after_colon = rest.strip_prefix(':')?;
    let (digits, has_dot) = match after_colon.strip_suffix('.') {
        Some(d) => (d, true),
        None => (after_colon, false),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(compact_duration(Some(digits), has_dot))
}

fn parse_compact_note(
    tok: &str,
    cursor: f64,
    default_velocity: i64,
    gate: f64,
) -> Result<(Value, f64), Stop> {
    let invalid = || -> Stop {
        match repr_arg(tok) {
            Ok(shown) => melody_err(format!("invalid compact melody token: {shown}")),
            Err(stop) => stop,
        }
    };

    let bytes = tok.as_bytes();
    let mut pos = 0;
    let first = *bytes.get(pos).ok_or_else(invalid)? as char;
    let mut pc = pitch_class(first).ok_or_else(invalid)?;
    pos += 1;
    if let Some(&acc @ (b'#' | b'b')) = bytes.get(pos) {
        pc += if acc == b'#' { 1 } else { -1 };
        pos += 1;
    }
    let oct_start = pos;
    if bytes.get(pos) == Some(&b'-') {
        pos += 1;
    }
    let oct_digits_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos == oct_digits_start {
        return Err(invalid());
    }
    let oct_s = &tok[oct_start..pos];

    let mut denom: Option<&str> = None;
    let mut has_dot = false;
    if bytes.get(pos) == Some(&b':') {
        pos += 1;
        let d_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == d_start {
            return Err(invalid());
        }
        denom = Some(&tok[d_start..pos]);
        if bytes.get(pos) == Some(&b'.') {
            has_dot = true;
            pos += 1;
        }
    }

    let mut vel_s: Option<&str> = None;
    if bytes.get(pos) == Some(&b'@') {
        pos += 1;
        let v_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == v_start {
            return Err(invalid());
        }
        vel_s = Some(&tok[v_start..pos]);
    }

    if pos != bytes.len() {
        return Err(invalid());
    }

    let octave = oct_s.parse::<i64>().map_err(|_| Stop::Fallback)?;
    let pitch = (octave + 2) * 12 + pc;
    if !(NOTE_PITCH_MIN..=NOTE_PITCH_MAX).contains(&pitch) {
        let shown = repr_arg(tok)?;
        return Err(melody_err(format!("pitch out of MIDI range in {shown}")));
    }
    let note_vel = match vel_s {
        None => default_velocity,
        Some(v) => v.parse::<i64>().map_err(|_| Stop::Fallback)?,
    };
    if !(NOTE_VELOCITY_MIN..=NOTE_VELOCITY_MAX).contains(&note_vel) {
        let shown = repr_arg(tok)?;
        return Err(melody_err(format!("velocity out of range in {shown}")));
    }
    let dur = compact_duration(denom, has_dot)?;
    let note = json!({
        "pitch": pitch,
        "start_time": round6(cursor),
        "duration": round6(dur * gate),
        "velocity": note_vel,
        "mute": false,
    });
    Ok((note, dur))
}

fn parse_compact_melody(text: &str, velocity: i64, gate: f64) -> Result<Vec<Value>, Stop> {
    if !text.is_ascii() {
        return Err(Stop::Fallback);
    }
    let replaced = text.replace('|', " ");
    let tokens: Vec<&str> = replaced.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(melody_err("melody must contain at least one note or rest"));
    }
    let mut notes = Vec::new();
    let mut cursor = 0.0;
    for tok in tokens {
        if let Some(rest_dur) = parse_compact_rest(tok) {
            cursor += rest_dur?;
            continue;
        }
        let (note, dur) = parse_compact_note(tok, cursor, velocity, gate)?;
        notes.push(note);
        cursor += dur;
    }
    Ok(notes)
}

fn abc_key_accidentals(raw_key: &str) -> Result<BTreeMap<char, i64>, Stop> {
    if !raw_key.is_ascii() {
        return Err(Stop::Fallback);
    }
    let cleaned = pystr::strip(raw_key)
        .to_ascii_lowercase()
        .replace("major", "")
        .replace("maj", "")
        .replace("minor", "m")
        .replace("min", "m")
        .replace(' ', "");
    let pairs: &[(&str, &[(char, i64)])] = &[
        ("c", &[]),
        ("am", &[]),
        ("g", &[('f', 1)]),
        ("em", &[('f', 1)]),
        ("d", &[('f', 1), ('c', 1)]),
        ("bm", &[('f', 1), ('c', 1)]),
        ("a", &[('f', 1), ('c', 1), ('g', 1)]),
        ("f#m", &[('f', 1), ('c', 1), ('g', 1)]),
        ("e", &[('f', 1), ('c', 1), ('g', 1), ('d', 1)]),
        ("c#m", &[('f', 1), ('c', 1), ('g', 1), ('d', 1)]),
        ("f", &[('b', -1)]),
        ("dm", &[('b', -1)]),
        ("bb", &[('b', -1), ('e', -1)]),
        ("gm", &[('b', -1), ('e', -1)]),
        ("eb", &[('b', -1), ('e', -1), ('a', -1)]),
        ("cm", &[('b', -1), ('e', -1), ('a', -1)]),
        ("ab", &[('b', -1), ('e', -1), ('a', -1), ('d', -1)]),
        ("fm", &[('b', -1), ('e', -1), ('a', -1), ('d', -1)]),
    ];
    let Some((_, accs)) = pairs.iter().find(|&&(k, _)| k == cleaned) else {
        let shown = repr_arg(raw_key)?;
        return Err(melody_err(format!(
            "unsupported ABC key signature: {shown}"
        )));
    };
    Ok(accs.iter().copied().collect())
}

fn parse_abc_unit_beats(raw_l: &str) -> Result<f64, Stop> {
    let Some((num_s, den_s)) = raw_l.split_once('/') else {
        let shown = repr_arg(raw_l)?;
        return Err(melody_err(format!("invalid ABC L: header {shown}")));
    };
    let num = num_s.trim().parse::<i64>().map_err(|_| Stop::Fallback)?;
    let den = den_s.trim().parse::<i64>().map_err(|_| Stop::Fallback)?;
    if num <= 0 || den <= 0 {
        let shown = repr_arg(raw_l)?;
        return Err(melody_err(format!("invalid ABC L: header {shown}")));
    }
    Ok(4.0 * (num as f64) / (den as f64))
}

fn parse_abc_duration(raw_dur: &str, unit_beats: f64) -> Result<f64, Stop> {
    if raw_dur.is_empty() {
        return Ok(unit_beats);
    }
    if let Some((num_s, den_s)) = raw_dur.split_once('/') {
        let num = if num_s.is_empty() {
            1
        } else {
            num_s.parse::<i64>().map_err(|_| Stop::Fallback)?
        };
        let den = if den_s.is_empty() {
            2
        } else {
            den_s.parse::<i64>().map_err(|_| Stop::Fallback)?
        };
        if den <= 0 {
            let shown = repr_arg(raw_dur)?;
            return Err(melody_err(format!("invalid ABC duration {shown}")));
        }
        return Ok(unit_beats * (num as f64 / den as f64));
    }
    let mult = raw_dur.parse::<i64>().map_err(|_| Stop::Fallback)?;
    Ok(unit_beats * (mult as f64))
}

fn parse_abc_melody(text: &str, velocity: i64, gate: f64) -> Result<Vec<Value>, Stop> {
    if !text.is_ascii() {
        return Err(Stop::Fallback);
    }
    let mut unit_beats = 0.5;
    let mut key_acc = BTreeMap::new();
    let mut body_lines = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.split('%').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && (bytes[0] as char).is_ascii_alphabetic() {
            let field = (bytes[0] as char).to_ascii_uppercase();
            let val = line[2..].trim();
            if field == 'L' {
                unit_beats = parse_abc_unit_beats(val)?;
            } else if field == 'K' {
                key_acc = abc_key_accidentals(val)?;
            }
        } else {
            body_lines.push(line);
        }
    }

    let body = body_lines.join(" ");
    let bytes = body.as_bytes();
    let mut pos = 0;
    let mut notes = Vec::new();
    let mut cursor = 0.0;
    let mut bar_acc: BTreeMap<char, i64> = BTreeMap::new();

    while pos < bytes.len() {
        if bytes[pos] == b'|' {
            bar_acc.clear();
            pos += 1;
            continue;
        }
        let start = pos;
        let mut cursor_pos = pos;
        let acc = match bytes[cursor_pos] {
            b'_' | b'^' | b'=' => {
                cursor_pos += 1;
                Some(bytes[cursor_pos - 1] as char)
            }
            _ => None,
        };
        let Some(&letter_b) = bytes.get(cursor_pos) else {
            pos += 1;
            continue;
        };
        let letter = letter_b as char;
        if !matches!(letter, 'A'..='G' | 'a'..='g' | 'z') {
            pos += 1;
            continue;
        }
        cursor_pos += 1;
        let oct_start = cursor_pos;
        while cursor_pos < bytes.len() && matches!(bytes[cursor_pos], b',' | b'\'') {
            cursor_pos += 1;
        }
        let oct_mod = &body[oct_start..cursor_pos];
        let dur_start = cursor_pos;
        while cursor_pos < bytes.len() && bytes[cursor_pos].is_ascii_digit() {
            cursor_pos += 1;
        }
        if cursor_pos < bytes.len() && bytes[cursor_pos] == b'/' {
            cursor_pos += 1;
            while cursor_pos < bytes.len() && bytes[cursor_pos].is_ascii_digit() {
                cursor_pos += 1;
            }
        }
        let dur_raw = &body[dur_start..cursor_pos];
        let full_match = &body[start..cursor_pos];
        pos = cursor_pos;

        let dur = parse_abc_duration(dur_raw, unit_beats)?;
        if letter != 'z' {
            let lower = letter.to_ascii_lowercase();
            if let Some(a) = acc {
                let offset = match a {
                    '^' => 1,
                    '_' => -1,
                    '=' => 0,
                    _ => unreachable!(),
                };
                bar_acc.insert(lower, offset);
            }
            let alt = bar_acc
                .get(&lower)
                .copied()
                .or_else(|| key_acc.get(&lower).copied())
                .unwrap_or(0);
            let base_oct = if letter.is_ascii_lowercase() { 5 } else { 4 };
            let ups = oct_mod.bytes().filter(|&b| b == b'\'').count() as i64;
            let downs = oct_mod.bytes().filter(|&b| b == b',').count() as i64;
            let octave = base_oct + ups - downs;
            let pc = pitch_class(lower).expect("validated A-Ga-g");
            let pitch = (octave + 1) * 12 + pc + alt;
            if !(NOTE_PITCH_MIN..=NOTE_PITCH_MAX).contains(&pitch) {
                let shown = repr_arg(full_match)?;
                return Err(melody_err(format!("ABC note out of MIDI range: {shown}")));
            }
            notes.push(json!({
                "pitch": pitch,
                "start_time": round6(cursor),
                "duration": round6(dur * gate),
                "velocity": velocity,
                "mute": false,
            }));
        }
        cursor += dur;
    }

    if notes.is_empty() {
        return Err(melody_err("ABC melody produced no notes"));
    }
    Ok(notes)
}

fn parse_melody(text: &str, notation: &str, velocity: i64, gate: f64) -> Result<Vec<Value>, Stop> {
    if !(NOTE_VELOCITY_MIN..=NOTE_VELOCITY_MAX).contains(&velocity) {
        return Err(melody_err(format!("velocity out of range: {velocity}")));
    }
    if !(gate > 0.0 && gate <= 1.0) {
        return Err(melody_err(format!(
            "gate must be in (0.0, 1.0], got {}",
            pystr::format_py_float(gate)
        )));
    }
    if !notation.is_ascii() {
        return Err(Stop::Fallback);
    }
    match pystr::strip(notation).to_ascii_lowercase().as_str() {
        "compact" => parse_compact_melody(text, velocity, gate),
        "abc" => parse_abc_melody(text, velocity, gate),
        _ => {
            let shown = repr_arg(notation)?;
            Err(melody_err(format!(
                "unsupported melody notation {shown}; use compact or abc"
            )))
        }
    }
}

fn extract_notes_array(payload: &Map<String, Value>) -> Result<Vec<Map<String, Value>>, Stop> {
    let raw_notes = payload
        .get("notes")
        .and_then(Value::as_array)
        .ok_or_else(internal_error)?;
    Ok(notes_without_ids(raw_notes))
}

fn parse_offending_indices(msg: &str) -> Vec<i64> {
    let Some((_, tail)) = msg.split_once("indices: [") else {
        return Vec::new();
    };
    let Some((inner, _)) = tail.split_once(']') else {
        return Vec::new();
    };
    inner
        .split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .collect()
}

fn write_composition_notes(
    runtime: &Runtime,
    track: i64,
    clip: i64,
    notes: Vec<Value>,
    mode: &str,
) -> Result<Map<String, Value>, Stop> {
    let mut client = runtime.client()?;
    let remote_cmd = if mode == "replace" {
        "replace_clip_notes"
    } else {
        "add_notes_to_clip"
    };
    call(
        &mut client,
        remote_cmd,
        json!({
            "track": track,
            "clip": clip,
            "notes": notes,
        }),
    )
}

pub fn execute_clip_theory(cmd: &ClipTheoryCmd, runtime: &Runtime) -> Option<ExitCode> {
    match cmd {
        ClipTheoryCmd::ChordsSet {
            track,
            clip,
            progression,
            key,
            voicing,
            bars_per_chord,
            rhythm,
            base_pitch,
            velocity,
            gate,
            mode,
        } => execute_command(
            runtime,
            "clip chords set",
            json!({
                "track": track,
                "clip": clip,
                "progression": progression,
                "key": key,
                "voicing": voicing,
                "mode": mode,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_mode = validate_composition_mode(mode)?;
                let (chords, notes) = build_chord_notes(
                    progression,
                    key.as_deref(),
                    *bars_per_chord,
                    *base_pitch,
                    voicing,
                    *velocity,
                    *gate,
                    rhythm.as_deref(),
                )?;
                let note_count = notes.len();
                let chord_count = chords.len();
                let mut result =
                    write_composition_notes(runtime, valid_track, valid_clip, notes, &valid_mode)?;
                result.insert("note_count".into(), json!(note_count));
                result.insert("chord_count".into(), json!(chord_count));
                result.insert("mode".into(), json!(valid_mode));
                executed(result)
            },
        ),
        ClipTheoryCmd::MelodySet {
            track,
            clip,
            text,
            file,
            notation,
            velocity,
            gate,
            mode,
        } => execute_command(
            runtime,
            "clip melody set",
            json!({
                "track": track,
                "clip": clip,
                "notation": notation,
                "mode": mode,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_mode = validate_composition_mode(mode)?;
                if text.is_some() == file.is_some() {
                    return Err(AppError::invalid_argument(
                        "Pass exactly one of --text or --file",
                        "Provide inline --text or --file path.",
                    )
                    .into());
                }
                let source = match text {
                    Some(t) => t.clone(),
                    None => {
                        let path = file.as_deref().expect("checked");
                        fs::read_to_string(path).map_err(|_| {
                            AppError::invalid_argument(
                                format!("melody file could not be read: {}", pystr::path_str(path)),
                                "Pass a readable UTF-8 file path.",
                            )
                        })?
                    }
                };
                let notes = parse_melody(&source, notation, *velocity, *gate)?;
                let note_count = notes.len();
                let mut result =
                    write_composition_notes(runtime, valid_track, valid_clip, notes, &valid_mode)?;
                result.insert("note_count".into(), json!(note_count));
                result.insert("notation".into(), json!(notation));
                result.insert("mode".into(), json!(valid_mode));
                executed(result)
            },
        ),
    }
}

pub fn execute_notes_theory(cmd: &NotesTheoryCmd, runtime: &Runtime) -> Option<ExitCode> {
    match cmd {
        NotesTheoryCmd::ImportMidi {
            track,
            clip,
            file,
            midi_track,
            mode,
        } => execute_command(
            runtime,
            "clip notes import-midi",
            json!({
                "track": track,
                "clip": clip,
                "file": pystr::path_str(file),
                "midi_track": midi_track,
                "mode": mode,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                if !mode.is_ascii() {
                    return Err(Stop::Fallback);
                }
                let valid_mode =
                    require_non_empty_string("mode", mode, "Use --mode add or replace.")?
                        .to_ascii_lowercase();
                if !matches!(valid_mode.as_str(), "add" | "replace") {
                    let shown = repr_arg(mode)?;
                    return Err(AppError::invalid_argument(
                        format!("mode must be one of add/replace, got {shown}"),
                        "Use --mode add or replace.",
                    )
                    .into());
                }
                if let Some(mt) = midi_track
                    && *mt < 0
                {
                    return Err(AppError::invalid_argument(
                        format!("midi_track must be >= 0, got {mt}"),
                        "Use a non-negative 0-based --midi-track index.",
                    )
                    .into());
                }
                let parsed = parse_midi_file(file, *midi_track).map_err(|msg| {
                    AppError::invalid_argument(
                        msg,
                        "Pass a valid PPQ Standard MIDI File (format 0 or 1).",
                    )
                })?;
                let notes = parsed
                    .get("notes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let imported_count = notes.len();
                let mut client = runtime.client()?;
                let mut result = if valid_mode == "replace" {
                    call(
                        &mut client,
                        "replace_clip_notes",
                        build_note_wire(valid_track, valid_clip, None, Some(notes)),
                    )?
                } else {
                    call(
                        &mut client,
                        "add_notes_to_clip",
                        build_note_wire(valid_track, valid_clip, None, Some(notes)),
                    )?
                };
                result.insert("imported_count".into(), json!(imported_count));
                result.insert("mode".into(), json!(valid_mode));
                result.insert("midi_format".into(), parsed["format"].clone());
                result.insert("ppq".into(), parsed["ppq"].clone());
                result.insert("midi_track".into(), json!(midi_track));
                executed(result)
            },
        ),
        NotesTheoryCmd::ExportMidi {
            track,
            clip,
            out,
            bpm,
        } => execute_command(
            runtime,
            "clip notes export-midi",
            json!({
                "track": track,
                "clip": clip,
                "out": pystr::path_str(out),
                "bpm": bpm,
            }),
            || {
                if runtime.read_only {
                    return Err(AppError::read_only_violation("clip notes export-midi").into());
                }
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(valid_track, valid_clip, None, None),
                )?;
                let notes = extract_notes_array(&existing)?;
                let tempo = match bpm {
                    Some(b) => *b,
                    None => {
                        let song = call(&mut client, "song_info", json!({}))?;
                        song.get("tempo")
                            .and_then(Value::as_f64)
                            .ok_or_else(internal_error)?
                    }
                };
                let exported =
                    export_midi(&notes, out, tempo, TICKS_PER_QUARTER).map_err(|msg| {
                        AppError::invalid_argument(
                            msg,
                            "Export a clip with at least one note and a valid --out path.",
                        )
                    })?;
                executed(exported)
            },
        ),
        NotesTheoryCmd::GrooveExtract {
            track,
            clip,
            grid,
            out,
        } => execute_command(
            runtime,
            "clip notes groove extract",
            json!({
                "track": track,
                "clip": clip,
                "grid": grid,
                "out": out.as_deref().map(pystr::path_str),
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(valid_track, valid_clip, None, None),
                )?;
                let raw_notes = existing
                    .get("notes")
                    .and_then(Value::as_array)
                    .ok_or_else(internal_error)?;
                if raw_notes.is_empty() {
                    return Err(AppError::invalid_argument(
                        "clip has no notes to extract a groove from",
                        "Pick a clip that contains MIDI notes.",
                    )
                    .into());
                }
                let mut transients = Vec::with_capacity(raw_notes.len());
                for note in raw_notes {
                    let start = note
                        .get("start_time")
                        .and_then(Value::as_f64)
                        .ok_or_else(internal_error)?;
                    let vel = note
                        .get("velocity")
                        .and_then(Value::as_i64)
                        .ok_or_else(internal_error)?;
                    let strength = ((vel as f64) / 127.0).clamp(0.0, 1.0);
                    transients.push((start, strength));
                }
                let profile =
                    extract_groove(&transients, grid, BEATS_PER_BAR, 6).map_err(|msg| {
                        AppError::invalid_argument(
                            msg,
                            "Use a grid that divides the bar, e.g. --grid 1/16.",
                        )
                    })?;
                let out_str = out.as_deref().map(pystr::path_str);
                if let Some(ref dest) = out_str {
                    let serialized = format!(
                        "{}\n",
                        output::dumps_indented(&Value::Object(profile.clone()))
                    );
                    if fs::write(dest, serialized).is_err() {
                        return Err(Stop::Fallback);
                    }
                }
                let mut result = Map::new();
                result.insert("path".into(), json!(out_str));
                for (k, v) in profile {
                    result.insert(k, v);
                }
                executed(result)
            },
        ),
        NotesTheoryCmd::TransposeInScale {
            track,
            clip,
            root,
            scale,
            degrees,
            filters,
        } => execute_command(
            runtime,
            "clip notes transpose-in-scale",
            json!({
                "track": track,
                "clip": clip,
                "root": root,
                "scale": scale,
                "degrees": degrees,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                if !ALL_SCALE_NAMES.contains(&scale.as_str()) {
                    let sorted_scales: Vec<String> =
                        ALL_SCALE_NAMES.iter().map(|s| pystr::repr_str(s)).collect();
                    let shown = repr_arg(scale)?;
                    return Err(AppError::invalid_argument(
                        format!(
                            "scale must be one of [{}], got {shown}",
                            sorted_scales.join(", ")
                        ),
                        "Use --scale with one of the supported scale names.",
                    )
                    .into());
                }
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?;
                let notes = extract_notes_array(&existing)?;
                let transformed = match transpose_in_scale(&notes, root, scale, *degrees) {
                    Ok(t) => t,
                    Err(msg) if msg.starts_with("transpose-in-scale would move") => {
                        let mut details = Map::new();
                        details.insert(
                            "offending_indices".into(),
                            json!(parse_offending_indices(&msg)),
                        );
                        return Err(AppError::with_code(
                            "INVALID_ARGUMENT",
                            msg,
                            Some(
                                "Reduce --degrees or narrow the filter to keep pitches in range."
                                    .to_string(),
                            ),
                            crate::errors::ExitCode::InvalidArgument,
                            Some(details),
                        )
                        .into());
                    }
                    Err(msg) => {
                        return Err(AppError::invalid_argument(
                            msg,
                            "Use a valid --root note name.",
                        )
                        .into());
                    }
                };
                let wire_notes: Vec<Value> = transformed.into_iter().map(Value::Object).collect();
                executed(call(
                    &mut client,
                    "replace_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), Some(wire_notes)),
                )?)
            },
        ),
        NotesTheoryCmd::Arpeggiate {
            track,
            clip,
            mode,
            rate,
            gate,
            filters,
            seed,
        } => execute_command(
            runtime,
            "clip notes arpeggiate",
            json!({
                "track": track,
                "clip": clip,
                "mode": mode,
                "rate": rate,
                "gate": gate,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
                "seed": seed,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                if !matches!(mode.as_str(), "up" | "down" | "updown" | "random") {
                    let shown = repr_arg(mode)?;
                    return Err(AppError::invalid_argument(
                        format!(
                            "mode must be one of ['down', 'random', 'up', 'updown'], got {shown}"
                        ),
                        "Use --mode up, down, updown, or random.",
                    )
                    .into());
                }
                let valid_gate =
                    require_float_in_range("gate", *gate, 0.0, 1.0, "Use --gate in (0.0, 1.0].")?;
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?;
                let notes = extract_notes_array(&existing)?;
                let rate_beats = parse_grid_to_beats(rate).map_err(|msg| {
                    AppError::invalid_argument(msg, "Use a grid string like '1/16'.")
                })?;
                let mut rng = default_rng(*seed);
                let transformed = arpeggiate(&notes, mode, rate_beats, valid_gate, &mut rng)
                    .map_err(|msg| {
                        AppError::invalid_argument(msg, "Use a grid string like '1/16'.")
                    })?;
                let wire_notes: Vec<Value> = transformed.into_iter().map(Value::Object).collect();
                executed(call(
                    &mut client,
                    "replace_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), Some(wire_notes)),
                )?)
            },
        ),
        NotesTheoryCmd::Euclidean {
            track,
            clip,
            pitch,
            steps,
            pulses,
            rotate,
            length,
            velocity,
            mode,
        } => execute_command(
            runtime,
            "clip notes euclidean",
            json!({
                "track": track,
                "clip": clip,
                "pitch": pitch,
                "steps": steps,
                "pulses": pulses,
                "rotate": rotate,
                "length": length,
                "velocity": velocity,
                "mode": mode,
            }),
            || {
                if !matches!(mode.as_str(), "replace" | "merge") {
                    let shown = repr_arg(mode)?;
                    return Err(AppError::invalid_argument(
                        format!("mode must be one of ['merge', 'replace'], got {shown}"),
                        "Use --mode replace or merge.",
                    )
                    .into());
                }
                require_int_in_range("steps", *steps, 1, 512, "Use --steps >= 1.")?;
                require_int_in_range("pulses", *pulses, 0, *steps, "Use 0 <= --pulses <= steps.")?;
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let notes = match euclidean_notes(
                    *pitch,
                    *steps as usize,
                    *pulses as usize,
                    *rotate as isize,
                    *length,
                    *velocity,
                ) {
                    Ok(n) => n,
                    Err(msg) if msg.contains("outside [") => {
                        let mut details = Map::new();
                        details.insert("offending_indices".into(), json!([]));
                        return Err(AppError::with_code(
                            "INVALID_ARGUMENT",
                            msg,
                            Some("Use --pitch and --velocity within the valid MIDI ranges.".into()),
                            crate::errors::ExitCode::InvalidArgument,
                            Some(details),
                        )
                        .into());
                    }
                    Err(msg) => {
                        return Err(AppError::invalid_argument(msg, "Use --length > 0.").into());
                    }
                };
                let wire_notes: Vec<Value> = notes.into_iter().map(Value::Object).collect();
                let mut client = runtime.client()?;
                if mode == "merge" {
                    executed(call(
                        &mut client,
                        "add_notes_to_clip",
                        build_note_wire(valid_track, valid_clip, None, Some(wire_notes)),
                    )?)
                } else {
                    let filters = json!({
                        "start_time": 0.0,
                        "end_time": *length,
                        "pitch": *pitch,
                    });
                    executed(call(
                        &mut client,
                        "replace_clip_notes",
                        build_note_wire(valid_track, valid_clip, Some(&filters), Some(wire_notes)),
                    )?)
                }
            },
        ),
        NotesTheoryCmd::Ratchet {
            track,
            clip,
            division,
            probability,
            filters,
            seed,
        } => execute_command(
            runtime,
            "clip notes ratchet",
            json!({
                "track": track,
                "clip": clip,
                "division": division,
                "probability": probability,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
                "seed": seed,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                require_int_in_range("division", *division, 1, 64, "Use --division >= 1.")?;
                let valid_prob = require_float_in_range(
                    "probability",
                    *probability,
                    0.0,
                    1.0,
                    "Use --probability in [0.0, 1.0].",
                )?;
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?;
                let notes = extract_notes_array(&existing)?;
                let mut rng = default_rng(*seed);
                let transformed =
                    ratchet_notes(&notes, *division as usize, valid_prob, &mut rng)
                        .map_err(|msg| AppError::invalid_argument(msg, "Use --division >= 1."))?;
                let wire_notes: Vec<Value> = transformed.into_iter().map(Value::Object).collect();
                executed(call(
                    &mut client,
                    "replace_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), Some(wire_notes)),
                )?)
            },
        ),
        NotesTheoryCmd::Retrograde {
            track,
            clip,
            loop_length,
            filters,
        } => execute_command(
            runtime,
            "clip notes retrograde",
            json!({
                "track": track,
                "clip": clip,
                "loop_length": loop_length,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                if *loop_length <= 0.0 {
                    return Err(AppError::invalid_argument(
                        format!(
                            "loop_length must be > 0, got {}",
                            pystr::format_py_float(*loop_length)
                        ),
                        "Use --loop-length > 0.",
                    )
                    .into());
                }
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?;
                let notes = extract_notes_array(&existing)?;
                for note in &notes {
                    let start = note
                        .get("start_time")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let dur = note.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
                    let end_time = start + dur;
                    if end_time > *loop_length {
                        return Err(AppError::invalid_argument(
                            format!(
                                "note ending at {} extends beyond loop_length {}",
                                pystr::format_py_float(end_time),
                                pystr::format_py_float(*loop_length)
                            ),
                            "Use a --loop-length covering every filtered note.",
                        )
                        .into());
                    }
                }
                let transformed = retrograde_notes(&notes, *loop_length).map_err(|msg| {
                    AppError::invalid_argument(
                        msg,
                        "Use a --loop-length covering every filtered note.",
                    )
                })?;
                let wire_notes: Vec<Value> = transformed.into_iter().map(Value::Object).collect();
                executed(call(
                    &mut client,
                    "replace_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), Some(wire_notes)),
                )?)
            },
        ),
        NotesTheoryCmd::ApplyGroove {
            track,
            clip,
            groove_file,
            timing_amount,
            velocity_amount,
            filters,
        } => execute_command(
            runtime,
            "clip notes apply-groove",
            json!({
                "track": track,
                "clip": clip,
                "groove_file": pystr::path_str(groove_file),
                "timing_amount": timing_amount,
                "velocity_amount": velocity_amount,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let valid_timing = require_float_in_range(
                    "timing_amount",
                    *timing_amount,
                    0.0,
                    1.0,
                    "Use --timing-amount in [0.0, 1.0].",
                )?;
                let valid_velocity = require_float_in_range(
                    "velocity_amount",
                    *velocity_amount,
                    0.0,
                    1.0,
                    "Use --velocity-amount in [0.0, 1.0].",
                )?;
                let profile = load_groove_profile(groove_file)?;
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?;
                let notes = extract_notes_array(&existing)?;
                let transformed =
                    apply_groove_default_bar(&notes, &profile, valid_timing, valid_velocity)?;
                executed(call(
                    &mut client,
                    "replace_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), Some(transformed)),
                )?)
            },
        ),
        NotesTheoryCmd::Analyze {
            track,
            clip,
            key,
            window_beats,
            filters,
        } => execute_command(
            runtime,
            "clip notes analyze",
            json!({
                "track": track,
                "clip": clip,
                "key": key,
                "window_beats": window_beats,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                if *window_beats <= 0.0 {
                    return Err(AppError::invalid_argument(
                        format!(
                            "window_beats must be > 0, got {}",
                            pystr::format_py_float(*window_beats)
                        ),
                        "Pass --window-beats with a positive beat length.",
                    )
                    .into());
                }
                let mut client = runtime.client()?;
                let existing = call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?;
                let notes = extract_notes_array(&existing)?;
                let analysis = analyze_notes(&notes, key.as_deref(), *window_beats)?;
                let mut result = Map::new();
                result.insert("track".into(), json!(*track));
                result.insert("clip".into(), json!(*clip));
                for (k, v) in analysis {
                    result.insert(k, v);
                }
                let human = format_chord_analysis_human(&result);
                Ok(Executed {
                    result,
                    human: Some(human),
                })
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_chord_notes_with_rhythm_and_roman_numerals() {
        let (chords, notes) = build_chord_notes(
            "i | VI",
            Some("A minor"),
            1.0,
            60,
            "close",
            90,
            0.98,
            Some("x~x~"),
        )
        .ok()
        .unwrap();
        assert_eq!(chords.len(), 2);
        assert_eq!(notes.len(), 12);
        let mut starts: Vec<f64> = notes
            .iter()
            .map(|n| n["start_time"].as_f64().unwrap())
            .collect();
        starts.sort_by(f64::total_cmp);
        starts.dedup();
        assert_eq!(starts, vec![0.0, 2.0, 4.0, 6.0]);
    }

    #[test]
    fn parses_compact_and_abc_melody() {
        let compact = parse_melody("c3:8 e3:8 g3:4. r:8 c4:4", "compact", 95, 1.0)
            .ok()
            .unwrap();
        assert_eq!(compact.len(), 4);
        assert_eq!(compact[0]["pitch"], 60);
        assert_eq!(compact[2]["duration"], 1.5);
        assert_eq!(compact[3]["start_time"], 3.0);

        let abc = "X:1\nL:1/8\nK:G\nG A B c | d2 ^c =c | f z e2 |";
        let abc_notes = parse_melody(abc, "abc", 100, 1.0).ok().unwrap();
        let summary: Vec<(i64, f64, f64)> = abc_notes
            .iter()
            .map(|n| {
                (
                    n["pitch"].as_i64().unwrap(),
                    n["start_time"].as_f64().unwrap(),
                    n["duration"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (67, 0.0, 0.5),
                (69, 0.5, 0.5),
                (71, 1.0, 0.5),
                (72, 1.5, 0.5),
                (74, 2.0, 1.0),
                (73, 3.0, 0.5),
                (72, 3.5, 0.5),
                (78, 4.0, 0.5),
                (76, 5.0, 1.0),
            ]
        );
    }

    #[test]
    fn parses_chords_and_melody_set_default_replace_mode() {
        let chords = parse_chords_set(&[
            "0".into(),
            "0".into(),
            "--key".into(),
            "A minor".into(),
            "--progression".into(),
            "i | VI".into(),
        ]);
        assert!(matches!(chords, Some(ClipTheoryCmd::ChordsSet { mode, .. }) if mode == "replace"));

        let melody = parse_melody_set(&[
            "0".into(),
            "0".into(),
            "--notation".into(),
            "compact".into(),
            "--text".into(),
            "c3:8 e3:8".into(),
        ]);
        assert!(matches!(melody, Some(ClipTheoryCmd::MelodySet { mode, .. }) if mode == "replace"));
    }
}
