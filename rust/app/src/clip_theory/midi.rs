//! Standard MIDI File (SMF format 0/1) parser and writer, matching
//! `src/ableton_cli/midi_import.py` and `src/ableton_cli/midi_export.py`.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::pystr;
use crate::remix::pyrand::{py_round_int, round6};

pub const TICKS_PER_QUARTER: i64 = 480;
const TEMPO_MIN: f64 = 20.0;
const TEMPO_MAX: f64 = 999.0;

fn read_vlq(data: &[u8], mut pos: usize) -> Result<(usize, usize), String> {
    let mut value: usize = 0;
    for _ in 0..4 {
        if pos >= data.len() {
            return Err("truncated variable-length quantity in MIDI track".to_string());
        }
        let byte = data[pos];
        pos += 1;
        value = (value << 7) | usize::from(byte & 0x7F);
        if (byte & 0x80) == 0 {
            return Ok((value, pos));
        }
    }
    Err("variable-length quantity exceeds 4 bytes".to_string())
}

fn validate_header(raw: &[u8]) -> Result<(u16, usize, usize), String> {
    if raw.len() < 14 || &raw[..4] != b"MThd" {
        return Err("not a valid Standard MIDI File (missing MThd header)".to_string());
    }
    let header_len = u32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    if header_len < 6 || raw.len() < 8 + header_len {
        return Err("truncated MIDI header chunk".to_string());
    }
    let fmt = u16::from_be_bytes([raw[8], raw[9]]);
    let _track_count = u16::from_be_bytes([raw[10], raw[11]]);
    let division = u16::from_be_bytes([raw[12], raw[13]]);
    if fmt != 0 && fmt != 1 {
        return Err(format!(
            "unsupported MIDI format {fmt}; expected format 0 or 1"
        ));
    }
    if (division & 0x8000) != 0 {
        return Err("SMPTE timecode division is not supported; use PPQ MIDI files".to_string());
    }
    if division == 0 {
        return Err(format!(
            "MIDI PPQ division must be positive, got {division}"
        ));
    }
    Ok((fmt, usize::from(division), 8 + header_len))
}

fn parse_chunks(raw: &[u8]) -> Result<(u16, usize, Vec<&[u8]>), String> {
    let (fmt, division, mut pos) = validate_header(raw)?;
    let mut tracks = Vec::new();
    while pos + 8 <= raw.len() {
        let tag = &raw[pos..pos + 4];
        let length =
            u32::from_be_bytes([raw[pos + 4], raw[pos + 5], raw[pos + 6], raw[pos + 7]]) as usize;
        let end = pos
            .checked_add(8)
            .and_then(|v| v.checked_add(length))
            .ok_or_else(|| "truncated MIDI chunk".to_string())?;
        if end > raw.len() {
            return Err("truncated MIDI chunk".to_string());
        }
        if tag == b"MTrk" {
            tracks.push(&raw[pos + 8..end]);
        }
        pos = end;
    }
    if tracks.is_empty() {
        return Err("MIDI file contains no MTrk track chunks".to_string());
    }
    Ok((fmt, division, tracks))
}

type ActiveMap = BTreeMap<(u8, u8), VecDeque<(u64, u8)>>;
type RawNote = (u64, u64, u8, u8);

fn record_note_off(
    stack: Option<&mut VecDeque<(u64, u8)>>,
    tick: u64,
    pitch: u8,
    raw_notes: &mut Vec<RawNote>,
) {
    let Some(queue) = stack else {
        return;
    };
    let Some((start_tick, velocity)) = queue.pop_front() else {
        return;
    };
    if tick > start_tick {
        raw_notes.push((start_tick, tick, pitch, velocity));
    }
}

fn consume_channel_event(
    data: &[u8],
    pos: usize,
    status: u8,
    tick: u64,
    active: &mut ActiveMap,
    raw_notes: &mut Vec<RawNote>,
) -> Result<usize, String> {
    let event_type = status & 0xF0;
    let channel = status & 0x0F;
    let param_count = if matches!(event_type, 0xC0 | 0xD0) {
        1
    } else {
        2
    };
    if pos + param_count > data.len() {
        return Err("truncated MIDI channel event".to_string());
    }
    let d1 = data[pos];
    let d2 = if param_count == 2 { data[pos + 1] } else { 0 };
    if event_type == 0x90 && d2 > 0 {
        active
            .entry((channel, d1))
            .or_default()
            .push_back((tick, d2));
    } else if event_type == 0x80 || (event_type == 0x90 && d2 == 0) {
        record_note_off(active.get_mut(&(channel, d1)), tick, d1, raw_notes);
    }
    Ok(pos + param_count)
}

fn consume_meta_event(track_data: &[u8], pos: usize) -> Result<(usize, bool), String> {
    if pos + 1 >= track_data.len() {
        return Err("truncated MIDI meta event".to_string());
    }
    let meta_type = track_data[pos + 1];
    let (meta_len, next_pos) = read_vlq(track_data, pos + 2)?;
    Ok((next_pos + meta_len, meta_type == 0x2F))
}

fn skip_sysex(track_data: &[u8], pos: usize) -> Result<usize, String> {
    let (length, after_header) = read_vlq(track_data, pos + 1)?;
    Ok(after_header + length)
}

fn consume_event(
    track_data: &[u8],
    mut pos: usize,
    tick: u64,
    running_status: Option<u8>,
    active: &mut ActiveMap,
    raw_notes: &mut Vec<RawNote>,
) -> Result<(usize, Option<u8>, bool), String> {
    if pos >= track_data.len() {
        return Err("unexpected end of MIDI track".to_string());
    }
    let byte = track_data[pos];
    if byte == 0xFF {
        let (next_pos, is_eot) = consume_meta_event(track_data, pos)?;
        return Ok((next_pos, None, is_eot));
    }
    if matches!(byte, 0xF0 | 0xF7) {
        return Ok((skip_sysex(track_data, pos)?, None, false));
    }
    let status = if (byte & 0x80) != 0 {
        pos += 1;
        byte
    } else {
        running_status.ok_or_else(|| "MIDI data byte without running status".to_string())?
    };
    let next_pos = consume_channel_event(track_data, pos, status, tick, active, raw_notes)?;
    Ok((next_pos, Some(status), false))
}

fn flush_unclosed(active: &ActiveMap, tick: u64, raw_notes: &mut Vec<RawNote>) {
    for ((_channel, pitch), stack) in active {
        for &(start_tick, velocity) in stack {
            if tick > start_tick {
                raw_notes.push((start_tick, tick, *pitch, velocity));
            }
        }
    }
}

fn parse_track_notes(track_data: &[u8]) -> Result<Vec<RawNote>, String> {
    let mut pos = 0;
    let mut tick: u64 = 0;
    let mut running_status: Option<u8> = None;
    let mut active = ActiveMap::new();
    let mut raw_notes = Vec::new();

    while pos < track_data.len() {
        let (delta, next_pos) = read_vlq(track_data, pos)?;
        pos = next_pos;
        tick += delta as u64;
        let (after_pos, next_status, finished) = consume_event(
            track_data,
            pos,
            tick,
            running_status,
            &mut active,
            &mut raw_notes,
        )?;
        pos = after_pos;
        running_status = next_status;
        if finished {
            break;
        }
    }

    flush_unclosed(&active, tick, &mut raw_notes);
    Ok(raw_notes)
}

fn select_tracks(track_count: usize, midi_track: Option<i64>) -> Result<Vec<usize>, String> {
    match midi_track {
        None => Ok((0..track_count).collect()),
        Some(idx) => {
            if idx < 0 || idx >= track_count as i64 {
                return Err(format!(
                    "midi_track index out of range: {idx} (0..{})",
                    track_count.saturating_sub(1)
                ));
            }
            Ok(vec![idx as usize])
        }
    }
}

/// Parses an SMF (format 0/1) file into metadata and beat-timed note objects.
pub fn parse_midi_file(
    raw_path: &str,
    midi_track: Option<i64>,
) -> Result<Map<String, Value>, String> {
    let raw = fs::read(raw_path)
        .map_err(|_| format!("MIDI file could not be read: {}", pystr::path_str(raw_path)))?;
    let (fmt, ppq, tracks) = parse_chunks(&raw)?;
    let selected = select_tracks(tracks.len(), midi_track)?;

    let mut notes = Vec::new();
    let ppq_f = ppq as f64;
    for &idx in &selected {
        for (start_tick, end_tick, pitch, velocity) in parse_track_notes(tracks[idx])? {
            notes.push((
                round6(start_tick as f64 / ppq_f),
                i64::from(pitch),
                i64::from(velocity).clamp(1, 127),
                round6((end_tick - start_tick) as f64 / ppq_f),
            ));
        }
    }
    notes.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let note_values: Vec<Value> = notes
        .into_iter()
        .map(|(start_time, pitch, velocity, duration)| {
            json!({
                "pitch": pitch,
                "start_time": start_time,
                "duration": duration,
                "velocity": velocity,
                "mute": false,
            })
        })
        .collect();

    let mut out = Map::new();
    out.insert("format".into(), json!(fmt));
    out.insert("ppq".into(), json!(ppq));
    out.insert("track_count".into(), json!(tracks.len()));
    out.insert("selected_tracks".into(), json!(selected));
    out.insert("notes".into(), Value::Array(note_values));
    Ok(out)
}

fn encode_vlq(mut value: u64) -> Vec<u8> {
    let mut out = vec![(value & 0x7F) as u8];
    value >>= 7;
    while value > 0 {
        out.push(((value & 0x7F) | 0x80) as u8);
        value >>= 7;
    }
    out.reverse();
    out
}

fn build_track_bytes(mut events: Vec<(i64, i32, Vec<u8>)>) -> Vec<u8> {
    events.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut track = Vec::new();
    let mut last_tick: i64 = 0;
    for (tick, _order, payload) in events {
        track.extend_from_slice(&encode_vlq((tick - last_tick) as u64));
        track.extend_from_slice(&payload);
        last_tick = tick;
    }
    track.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    track
}

/// Writes notes to a format-0 SMF file and returns export metadata.
pub fn export_midi(
    notes: &[Map<String, Value>],
    out_path: &str,
    bpm: f64,
    ticks_per_quarter: i64,
) -> Result<Map<String, Value>, String> {
    if notes.is_empty() {
        return Err("notes must not be empty".to_string());
    }
    if !(TEMPO_MIN..=TEMPO_MAX).contains(&bpm) {
        return Err(format!(
            "bpm must be in [20, 999], got {}",
            pystr::format_py_float(bpm)
        ));
    }

    let tempo_us = py_round_int(60_000_000.0 / bpm) as u32;
    let tempo_bytes = tempo_us.to_be_bytes();
    let mut events = vec![(
        0i64,
        0i32,
        vec![
            0xFF,
            0x51,
            0x03,
            tempo_bytes[1],
            tempo_bytes[2],
            tempo_bytes[3],
        ],
    )];

    let ppq_f = ticks_per_quarter as f64;
    for (index, note) in notes.iter().enumerate() {
        let pitch = note.get("pitch").and_then(Value::as_i64).unwrap_or(0) as u8;
        let start_time = note
            .get("start_time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let duration = note.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        let start = py_round_int(start_time * ppq_f);
        let end = py_round_int((start_time + duration) * ppq_f);
        if end <= start {
            return Err(format!("notes[{index}] duration is shorter than one tick"));
        }
        let velocity = note
            .get("velocity")
            .and_then(Value::as_i64)
            .unwrap_or(100)
            .clamp(1, 127) as u8;
        events.push((start, 2, vec![0x90, pitch, velocity]));
        events.push((end, 1, vec![0x80, pitch, 0]));
    }

    let track = build_track_bytes(events);
    let mut data = Vec::with_capacity(14 + 8 + track.len());
    data.extend_from_slice(b"MThd");
    data.extend_from_slice(&6u32.to_be_bytes());
    data.extend_from_slice(&0u16.to_be_bytes());
    data.extend_from_slice(&1u16.to_be_bytes());
    data.extend_from_slice(&(ticks_per_quarter as u16).to_be_bytes());
    data.extend_from_slice(b"MTrk");
    data.extend_from_slice(&(track.len() as u32).to_be_bytes());
    data.extend_from_slice(&track);

    let dest = Path::new(out_path);
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create directory: {e}"))?;
    }
    fs::write(dest, &data).map_err(|e| format!("failed to write MIDI file: {e}"))?;

    let mut result = Map::new();
    result.insert("out".into(), json!(pystr::path_str(out_path)));
    result.insert("note_count".into(), json!(notes.len()));
    result.insert("bpm".into(), json!(bpm));
    result.insert("ppq".into(), json!(ticks_per_quarter));
    result.insert("bytes".into(), json!(data.len()));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-midi-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        dir.join("test.mid")
    }

    #[test]
    fn round_trips_export_and_import_smf() {
        let path = temp_path("roundtrip");
        let path_str = path.to_string_lossy().into_owned();
        let mut n1 = Map::new();
        n1.insert("pitch".into(), json!(60));
        n1.insert("start_time".into(), json!(0.0));
        n1.insert("duration".into(), json!(1.0));
        n1.insert("velocity".into(), json!(100));
        n1.insert("mute".into(), json!(false));

        let mut n2 = Map::new();
        n2.insert("pitch".into(), json!(64));
        n2.insert("start_time".into(), json!(1.0));
        n2.insert("duration".into(), json!(0.5));
        n2.insert("velocity".into(), json!(90));
        n2.insert("mute".into(), json!(false));

        let exported = export_midi(&[n1, n2], &path_str, 120.0, TICKS_PER_QUARTER).unwrap();
        assert_eq!(exported["note_count"], 2);
        assert_eq!(exported["ppq"], 480);

        let parsed = parse_midi_file(&path_str, None).unwrap();
        assert_eq!(parsed["format"], 0);
        assert_eq!(parsed["ppq"], 480);
        assert_eq!(parsed["track_count"], 1);
        assert_eq!(parsed["notes"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["notes"][0]["pitch"], 60);
        assert_eq!(parsed["notes"][1]["duration"], 0.5);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn rejects_invalid_smf_and_export_errors() {
        let bad = temp_path("bad");
        fs::write(&bad, b"NOT_MIDI").unwrap();
        let err = parse_midi_file(&bad.to_string_lossy(), None).unwrap_err();
        assert!(err.contains("missing MThd header"));
        let _ = fs::remove_file(&bad);

        let out = temp_path("empty");
        let err = export_midi(&[], &out.to_string_lossy(), 120.0, 480).unwrap_err();
        assert_eq!(err, "notes must not be empty");
        let mut short_note = Map::new();
        short_note.insert("pitch".into(), json!(60));
        short_note.insert("start_time".into(), json!(0.0));
        short_note.insert("duration".into(), json!(0.0001));
        short_note.insert("velocity".into(), json!(100));
        let err = export_midi(&[short_note], &out.to_string_lossy(), 120.0, 480).unwrap_err();
        assert_eq!(err, "notes[0] duration is shorter than one tick");
    }
}
