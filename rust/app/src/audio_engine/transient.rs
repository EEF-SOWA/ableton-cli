//! Offline transient analysis matching `src/ableton_cli/audio_analysis/transient.py`.

use std::fs;
use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::pystr;

use super::io::{audio_error, expand_and_normalize_path, read_wav};

pub const ANALYSIS_VERSION: &str = "builtin_energy_flux_v1";
const BPM_MIN: f64 = 20.0;
const BPM_MAX: f64 = 999.0;

#[derive(Clone, Copy, Debug)]
pub struct TransientAnalysisConfig {
    pub window_ms: f64,
    pub hop_ms: f64,
    pub smooth_hops: i64,
    pub local_window_ms: f64,
    pub threshold_scale: f64,
    pub min_distance_beats: f64,
    pub boundary_merge_beats: f64,
    pub round_beats: u32,
}

pub const DEFAULT_TRANSIENT_ANALYSIS_CONFIG: TransientAnalysisConfig = TransientAnalysisConfig {
    window_ms: 20.0,
    hop_ms: 5.0,
    smooth_hops: 3,
    local_window_ms: 120.0,
    threshold_scale: 1.5,
    min_distance_beats: 0.10,
    boundary_merge_beats: 0.03,
    round_beats: 6,
};

#[derive(Clone, Copy, Debug)]
struct Candidate {
    beat: f64,
    strength: f64,
}

pub fn round_digits(value: f64, digits: u32) -> f64 {
    let scale = 10_f64.powi(digits as i32);
    let rounded = (value * scale).round_ties_even() / scale;
    if rounded == 0.0 { 0.0 } else { rounded }
}

pub fn validate_bpm(bpm: f64) -> Result<f64, Stop> {
    if !(BPM_MIN..=BPM_MAX).contains(&bpm) {
        return Err(audio_error(
            format!(
                "bpm must be between 20.0 and 999.0, got {}",
                pystr::format_py_float(bpm)
            ),
            "Use a realistic tempo between 20.0 and 999.0 BPM.",
        ));
    }
    Ok(bpm)
}

pub fn validate_max_slices(max_slices: i64) -> Result<i64, Stop> {
    if max_slices <= 0 {
        return Err(audio_error(
            format!("max_slices must be > 0, got {max_slices}"),
            "Use a positive --max-slices value.",
        ));
    }
    Ok(max_slices)
}

pub fn require_pcm_wav_path(raw: &str) -> Result<PathBuf, Stop> {
    let audio_path = expand_and_normalize_path(raw)?;
    if !audio_path.exists() {
        return Err(audio_error(
            format!("audio file not found: {}", audio_path.display()),
            "Pass an existing PCM WAV file.",
        ));
    }
    if !audio_path.is_file() {
        return Err(audio_error(
            format!("audio path is not a file: {}", audio_path.display()),
            "Pass an existing PCM WAV file.",
        ));
    }
    let resolved = fs::canonicalize(&audio_path).map_err(|_| Stop::Fallback)?;
    let is_wav = resolved
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));
    if !is_wav {
        return Err(audio_error(
            format!(
                "transient analysis requires a PCM WAV file, got {}",
                resolved.display()
            ),
            "Use a .wav file encoded as PCM.",
        ));
    }
    Ok(resolved)
}

pub fn analyze_transients(
    raw_path: &str,
    bpm: f64,
    max_slices: i64,
) -> Result<Map<String, Value>, Stop> {
    analyze_transients_with_config(raw_path, bpm, max_slices, DEFAULT_TRANSIENT_ANALYSIS_CONFIG)
}

pub fn analyze_transients_with_config(
    raw_path: &str,
    bpm: f64,
    max_slices: i64,
    config: TransientAnalysisConfig,
) -> Result<Map<String, Value>, Stop> {
    let valid_bpm = validate_bpm(bpm)?;
    let valid_max_slices = validate_max_slices(max_slices)?;
    let audio_path = require_pcm_wav_path(raw_path)?;
    let audio_path_str = audio_path.to_string_lossy().into_owned();
    let data = read_wav(&audio_path_str)?;
    let duration_sec = data.duration_sec();
    let duration_beats = duration_sec * valid_bpm / 60.0;
    let sample_rate = data.sample_rate;
    let channels = data.channels;
    let sample_width = data.sample_width;

    let (flux_peak, peaks) = audio_analysis_rs::port::onset_candidates(
        data.frames,
        i64::from(channels),
        i64::from(sample_width),
        i64::from(sample_rate),
        valid_bpm,
        config.window_ms,
        config.hop_ms,
        config.smooth_hops,
        config.local_window_ms,
        config.threshold_scale,
    )
    .map_err(|_| Stop::Fallback)?;

    let candidates: Vec<Candidate> = peaks
        .into_iter()
        .map(|(beat, strength)| Candidate { beat, strength })
        .collect();
    let filtered = filter_candidates(candidates, duration_beats, valid_max_slices, config);

    let onset_points: Vec<f64> = filtered
        .iter()
        .map(|c| round_digits(c.beat, config.round_beats))
        .collect();
    let onset_strengths = normalized_strengths(&filtered);
    let slice_points = build_slice_points(&onset_points, duration_beats, config);
    let slice_ranges: Vec<Value> = slice_points
        .windows(2)
        .enumerate()
        .map(|(index, pair)| {
            let start = pair[0];
            let end = pair[1];
            json!({
                "index": index,
                "slice_start": start,
                "slice_end": end,
                "duration_beats": round_digits(end - start, config.round_beats),
            })
        })
        .collect();
    let warnings: Vec<&'static str> = if onset_points.is_empty() {
        vec!["LOW_CONFIDENCE"]
    } else {
        vec![]
    };
    let confidence = compute_confidence(&filtered, flux_peak, &warnings);

    let mut out = Map::new();
    out.insert("path".into(), json!(audio_path_str));
    out.insert("bpm".into(), json!(valid_bpm));
    out.insert("sample_rate".into(), json!(sample_rate));
    out.insert("channels".into(), json!(channels));
    out.insert("duration_sec".into(), json!(round_digits(duration_sec, 6)));
    out.insert(
        "duration_beats".into(),
        json!(round_digits(duration_beats, config.round_beats)),
    );
    out.insert("analysis_version".into(), json!(ANALYSIS_VERSION));
    out.insert("onset_points_beats".into(), json!(onset_points));
    out.insert("onset_strengths".into(), json!(onset_strengths));
    out.insert("slice_points_beats".into(), json!(slice_points));
    out.insert("slice_ranges".into(), Value::Array(slice_ranges));
    out.insert("confidence".into(), json!(confidence));
    out.insert("warnings".into(), json!(warnings));
    Ok(out)
}

fn normalized_strengths(candidates: &[Candidate]) -> Vec<f64> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let peak = candidates
        .iter()
        .map(|c| c.strength)
        .fold(f64::NEG_INFINITY, f64::max);
    if peak <= 0.0 {
        return vec![0.0; candidates.len()];
    }
    candidates
        .iter()
        .map(|c| round_digits(c.strength / peak, 6))
        .collect()
}

fn filter_candidates(
    mut candidates: Vec<Candidate>,
    duration_beats: f64,
    max_slices: i64,
    config: TransientAnalysisConfig,
) -> Vec<Candidate> {
    candidates.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    let upper = duration_beats - config.boundary_merge_beats;
    let in_bounds = candidates
        .into_iter()
        .filter(|c| c.beat >= config.boundary_merge_beats && c.beat <= upper);

    let mut merged: Vec<Candidate> = Vec::new();
    for candidate in in_bounds {
        if let Some(last) = merged.last_mut()
            && candidate.beat - last.beat < config.min_distance_beats
        {
            if candidate.strength > last.strength {
                *last = candidate;
            }
            continue;
        }
        merged.push(candidate);
    }

    let max_onsets = (max_slices - 1).max(0) as usize;
    if merged.len() > max_onsets {
        merged.sort_by(|a, b| b.strength.total_cmp(&a.strength));
        merged.truncate(max_onsets);
        merged.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    }
    merged
}

fn build_slice_points(
    onset_points: &[f64],
    duration_beats: f64,
    config: TransientAnalysisConfig,
) -> Vec<f64> {
    let rounded_end = round_digits(duration_beats.max(0.0), config.round_beats);
    let mut points = vec![0.0];
    for &onset in onset_points {
        if onset <= config.boundary_merge_beats {
            continue;
        }
        if onset >= rounded_end - config.boundary_merge_beats {
            continue;
        }
        points.push(round_digits(onset, config.round_beats));
    }
    points.push(rounded_end);
    points
}

fn compute_confidence(candidates: &[Candidate], flux_peak: f64, warnings: &[&str]) -> f64 {
    if !warnings.is_empty() || candidates.is_empty() || flux_peak <= 0.0 {
        return 0.0;
    }
    let total: f64 = candidates.iter().map(|c| c.strength).sum();
    let mean_strength = total / candidates.len() as f64;
    let density_bonus = (candidates.len() as f64 * 0.02).min(0.25);
    let raw = ((mean_strength / flux_peak) * 0.75 + density_bonus).clamp(0.0, 1.0);
    round_digits(raw, 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_impulse_wav(path: &std::path::Path, bpm: f64, beats: f64, impulses: &[(f64, f64)]) {
        let sample_rate: u32 = 44100;
        let frame_count = (f64::from(sample_rate) * beats * 60.0 / bpm) as usize;
        let mut impulse_frames = vec![0i16; frame_count * 2];
        for &(beat, amp) in impulses {
            let idx = (beat * 60.0 / bpm * f64::from(sample_rate)).round() as usize;
            if idx < frame_count {
                let val = (amp.clamp(-1.0, 1.0) * 32767.0) as i16;
                impulse_frames[idx * 2] = val;
                impulse_frames[idx * 2 + 1] = val;
            }
        }
        let mut pcm = Vec::with_capacity(impulse_frames.len() * 2);
        for s in impulse_frames {
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        let data_len = pcm.len() as u32;
        let riff_len = 36 + data_len;
        let mut wav = Vec::with_capacity(44 + pcm.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_len.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.extend_from_slice(&pcm);
        fs::write(path, wav).unwrap();
    }

    #[test]
    fn analyzes_impulses_and_silence() {
        let dir = std::env::temp_dir().join(format!("ableton_trans_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("break.wav");
        write_impulse_wav(&wav_path, 120.0, 4.0, &[(1.0, 0.9), (2.5, 0.8)]);

        let res = analyze_transients(wav_path.to_str().unwrap(), 120.0, 16)
            .ok()
            .unwrap();
        assert_eq!(res["analysis_version"], json!(ANALYSIS_VERSION));
        assert_eq!(res["warnings"], json!([]));
        let onsets = res["onset_points_beats"].as_array().unwrap();
        assert_eq!(onsets.len(), 2);
        assert!((onsets[0].as_f64().unwrap() - 1.0).abs() < 0.04);
        assert!((onsets[1].as_f64().unwrap() - 2.5).abs() < 0.04);

        let silence_path = dir.join("silence.wav");
        write_impulse_wav(&silence_path, 120.0, 2.0, &[]);
        let sres = analyze_transients(silence_path.to_str().unwrap(), 120.0, 8)
            .ok()
            .unwrap();
        assert_eq!(sres["warnings"], json!(["LOW_CONFIDENCE"]));
        assert_eq!(sres["slice_points_beats"], json!([0.0, 2.0]));
        assert_eq!(sres["confidence"], json!(0.0));

        let _ = fs::remove_dir_all(&dir);
    }
}
