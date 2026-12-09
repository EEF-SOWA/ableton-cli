//! Replace an audio clip's source WAV file offline (`liveset/ops/clip_audio.py`).

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::media::{find_project_root, resolve_path_like_python};
use super::super::model::{require, require_mut_by_path};
use super::super::xml::{XmlNode, require_xml_text};
use super::automation::{AutomationScope, resolve_owner};
use super::follow_actions::locate_clip;

const WAV_HEADER_LIMIT: usize = 1 << 20;
const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

fn expanduser_and_resolve(raw: &str) -> Result<PathBuf, Stop> {
    let path_str = pystr::path_str(raw);
    let expanded = if path_str == "~" {
        let home = std::env::var_os("HOME")
            .and_then(|v| v.into_string().ok())
            .filter(|s| !s.is_empty())
            .ok_or(Stop::Fallback)?;
        PathBuf::from(home)
    } else if let Some(rest) = path_str.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .and_then(|v| v.into_string().ok())
            .filter(|s| !s.is_empty())
            .ok_or(Stop::Fallback)?;
        PathBuf::from(home).join(rest)
    } else if path_str.starts_with('~') {
        return Err(Stop::Fallback);
    } else {
        PathBuf::from(&path_str)
    };
    Ok(resolve_path_like_python(&expanded))
}

fn read_u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = buf.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn is_uncompressed_fmt(header: &[u8], offset: usize, size: usize) -> bool {
    if size < 14 || offset + 22 > header.len() {
        return false;
    }
    let Some(audio_format) = read_u16_le(header, offset + 8) else {
        return false;
    };
    if matches!(audio_format, WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT) {
        return true;
    }
    audio_format == WAVE_FORMAT_EXTENSIBLE
        && size >= 40
        && offset + 48 <= header.len()
        && read_u16_le(header, offset + 32)
            .is_some_and(|sub| matches!(sub, WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT))
}

pub fn wav_frames_and_rate(path: &Path) -> Result<(u64, u64), Stop> {
    let not_wav = || {
        invalid(
            format!("audio_path is not a readable WAV file: {}", path.display()),
            "Convert the replacement audio to WAV; its header gives Live the sample length.",
        )
    };
    let file = File::open(path).map_err(|_| not_wav())?;
    let mut header = Vec::new();
    file.take(WAV_HEADER_LIMIT as u64)
        .read_to_end(&mut header)
        .map_err(|_| not_wav())?;

    if header.get(0..4) != Some(b"RIFF") || header.get(8..12) != Some(b"WAVE") {
        return Err(not_wav());
    }

    let mut rate: u32 = 0;
    let mut block_align: u16 = 0;
    let mut offset: usize = 12;
    while offset + 8 <= header.len() {
        let chunk_id = &header[offset..offset + 4];
        let size = read_u32_le(&header, offset + 4).unwrap() as usize;
        if chunk_id == b"fmt " {
            if !is_uncompressed_fmt(&header, offset, size) {
                return Err(not_wav());
            }
            rate = read_u32_le(&header, offset + 12).ok_or_else(not_wav)?;
            block_align = read_u16_le(&header, offset + 20).ok_or_else(not_wav)?;
        } else if chunk_id == b"data" && rate != 0 && block_align != 0 {
            return Ok(((size / block_align as usize) as u64, rate as u64));
        }
        let padded = size + (size % 2);
        let Some(next) = offset.checked_add(8).and_then(|o| o.checked_add(padded)) else {
            break;
        };
        offset = next;
    }
    Err(not_wav())
}

fn clamp_markers(clip: &mut XmlNode, duration: f64) -> Result<(), Stop> {
    let error = || {
        invalid(
            "Cannot clamp clip markers with missing or invalid timing data",
            "Check the clip's warp and loop markers in Live, or omit --clamp-markers.",
        )
    };
    let markers = clip.findall("WarpMarkers/WarpMarker");
    let mut points = Vec::with_capacity(markers.len());
    for marker in markers {
        let sec: f64 = marker
            .get("SecTime")
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(error)?;
        let beat: f64 = marker
            .get("BeatTime")
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(error)?;
        if !sec.is_finite() || !beat.is_finite() {
            return Err(error());
        }
        points.push((sec, beat));
    }
    if points.len() < 2
        || points
            .windows(2)
            .any(|w| w[1].0 <= w[0].0 || w[1].1 <= w[0].1)
    {
        return Err(error());
    }
    let mut chosen = (points[0], points[1]);
    for w in points.windows(2) {
        chosen = (w[0], w[1]);
        if duration <= w[1].0 {
            break;
        }
    }
    let ((s1, b1), (s2, b2)) = chosen;
    let end_beat = b1 + (duration - s1) * (b2 - b1) / (s2 - s1);
    let is_warped = clip
        .child("IsWarped")
        .and_then(|el| el.get("Value"))
        .is_some_and(|v| v == "true");
    let loop_limit = if is_warped { end_beat } else { duration };

    let specs: [(&str, Option<&str>, f64); 3] = [
        ("LoopEnd", Some("LoopStart"), loop_limit),
        ("HiddenLoopEnd", Some("HiddenLoopStart"), loop_limit),
        ("OutMarker", None, end_beat),
    ];

    // Validate all before mutating.
    let mut updates: Vec<(&str, String)> = Vec::new();
    for (end_tag, start_tag, limit) in specs {
        let Some(marker) = clip.find(&format!("Loop/{end_tag}")) else {
            continue;
        };
        let end_val: f64 = marker
            .get("Value")
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(error)?;
        if end_val <= limit {
            continue;
        }
        if let Some(st) = start_tag
            && let Some(start_marker) = clip.find(&format!("Loop/{st}"))
        {
            let start_val: f64 = start_marker
                .get("Value")
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(error)?;
            if start_val >= limit {
                return Err(error());
            }
        }
        updates.push((end_tag, pystr::format_py_float(limit)));
    }

    for (tag, val) in updates {
        if let Some(marker) = clip.find_mut(&format!("Loop/{tag}")) {
            marker.set("Value", val);
        }
    }
    Ok(())
}

fn set_or_create_value(parent: &mut XmlNode, tag: &str, value: &str) {
    if let Some(child) = parent.child_mut(tag) {
        child.set("Value", value);
    } else {
        parent.sub_element(tag).set("Value", value);
    }
}

fn relative_info(resolved_audio: &Path, output_raw: &str) -> (String, i64) {
    let output_path = PathBuf::from(pystr::path_str(output_raw));
    let Some(project_root) = find_project_root(&output_path) else {
        return (String::new(), 0);
    };
    let Ok(rel) = resolved_audio.strip_prefix(&project_root) else {
        return (String::new(), 0);
    };
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect();
    (parts.join("/"), 3)
}

#[allow(clippy::too_many_arguments)]
pub fn replace_clip_audio(
    document: &mut LiveSetDocument,
    scope: &AutomationScope,
    scene: Option<i64>,
    start: Option<f64>,
    audio_raw: &str,
    output_raw: &str,
    clamp: bool,
) -> Result<Map<String, Value>, Stop> {
    let resolved_audio = expanduser_and_resolve(audio_raw)?;
    let resolved_audio_str = resolved_audio.to_str().ok_or(Stop::Fallback)?.to_string();
    let is_file = fs::metadata(&resolved_audio)
        .map(|m| m.is_file())
        .unwrap_or(false);
    if !is_file {
        return Err(invalid(
            format!("audio_path does not exist or is not a file: {resolved_audio_str}"),
            "Pass an existing audio file path to --audio-path.",
        ));
    }
    require_xml_text("audio_path", &resolved_audio_str)?;

    let (owner_ref, scope_payload) = resolve_owner(document, scope)?;
    let (clip_loc, clip_tag, previous_path) = {
        let owner = owner_ref.get(document);
        let loc = locate_clip(document, owner, scene, start)?;
        let clip = loc.get(owner);
        if clip.tag != "AudioClip" {
            return Err(invalid(
                format!("target clip is a {}, not an AudioClip", clip.tag),
                "Select an audio clip on an audio track.",
            ));
        }
        let sample_ref = require(document, clip, "SampleRef", "AudioClip")?;
        let file_ref = require(document, sample_ref, "FileRef", "SampleRef")?;
        let prev_path = file_ref
            .child("Path")
            .and_then(|e| e.get("Value"))
            .filter(|v| !v.is_empty())
            .or_else(|| {
                file_ref
                    .child("RelativePath")
                    .and_then(|e| e.get("Value"))
                    .filter(|v| !v.is_empty())
            })
            .unwrap_or("")
            .to_string();
        (loc, clip.tag.clone(), prev_path)
    };

    let (frames, sample_rate) = wav_frames_and_rate(&resolved_audio)?;
    let stat = fs::metadata(&resolved_audio).map_err(|_| Stop::Fallback)?;
    let file_size = stat.len();
    let mtime_secs = stat
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());

    let (relative_path, relative_path_type) = relative_info(&resolved_audio, output_raw);

    let doc_path = document.path_str.clone();
    let mut owner_clone = owner_ref.get(document).clone();
    let clip_mut = clip_loc.get_mut(&mut owner_clone);
    if clamp {
        clamp_markers(clip_mut, frames as f64 / sample_rate as f64)?;
    }

    let sample_ref_mut = require_mut_by_path(&doc_path, clip_mut, "SampleRef", "AudioClip")?;
    {
        let file_ref_mut = require_mut_by_path(&doc_path, sample_ref_mut, "FileRef", "SampleRef")?;
        set_or_create_value(file_ref_mut, "Path", &resolved_audio_str);
        set_or_create_value(file_ref_mut, "RelativePath", &relative_path);
        set_or_create_value(
            file_ref_mut,
            "RelativePathType",
            &relative_path_type.to_string(),
        );
        if let Some(el) = file_ref_mut.child_mut("OriginalFileSize") {
            el.set("Value", file_size.to_string());
        }
        if let Some(el) = file_ref_mut.child_mut("OriginalCrc") {
            el.set("Value", "0");
        }
    }
    if let Some(el) = sample_ref_mut.child_mut("LastModDate") {
        el.set("Value", mtime_secs.to_string());
    }
    if let Some(el) = sample_ref_mut.child_mut("DefaultDuration") {
        el.set("Value", frames.to_string());
    }
    if let Some(el) = sample_ref_mut.child_mut("DefaultSampleRate") {
        el.set("Value", sample_rate.to_string());
    }
    *owner_ref.get_mut(document) = owner_clone;

    Ok(output::object(json!({
        "scope": scope_payload,
        "scene": scene,
        "start": start,
        "clip": clip_tag,
        "previous_path": previous_path,
        "audio_path": resolved_audio_str,
        "relative_path": relative_path,
        "relative_path_type": relative_path_type,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn pack_wav(fmt_body: &[u8], data_size: u32, junk: &[u8]) -> Vec<u8> {
        let mut chunks = Vec::new();
        chunks.extend_from_slice(b"fmt ");
        chunks.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
        chunks.extend_from_slice(fmt_body);
        if !junk.is_empty() {
            chunks.extend_from_slice(b"JUNK");
            chunks.extend_from_slice(&(junk.len() as u32).to_le_bytes());
            chunks.extend_from_slice(junk);
            if junk.len() % 2 == 1 {
                chunks.push(0);
            }
        }
        chunks.extend_from_slice(b"data");
        chunks.extend_from_slice(&data_size.to_le_bytes());
        chunks.resize(chunks.len() + data_size as usize, 0);

        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(&chunks);
        wav
    }

    #[test]
    fn wav_parser_supports_float_extensible_and_odd_chunks() {
        let mut float_fmt = Vec::new();
        float_fmt.extend_from_slice(&3u16.to_le_bytes());
        float_fmt.extend_from_slice(&2u16.to_le_bytes());
        float_fmt.extend_from_slice(&48000u32.to_le_bytes());
        float_fmt.extend_from_slice(&(48000u32 * 8).to_le_bytes());
        float_fmt.extend_from_slice(&8u16.to_le_bytes());
        float_fmt.extend_from_slice(&32u16.to_le_bytes());

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ableton_cli_wav_test_{stamp}.wav"));
        {
            let mut f = File::create(&path).unwrap();
            f.write_all(&pack_wav(&float_fmt, 800, b"hello")).unwrap();
        }
        let res = wav_frames_and_rate(&path).ok();
        let _ = fs::remove_file(&path);
        assert_eq!(res, Some((100, 48000)));
    }
}
