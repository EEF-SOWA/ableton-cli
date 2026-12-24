//! Offline PCM WAV reader and path validation, matching `src/ableton_cli/audio_analysis/io.py`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::errors::{AppError, Stop};
use crate::gui::expanduser;
use crate::pystr;

#[derive(Clone, Debug)]
pub struct AudioData {
    #[expect(dead_code, reason = "mirrors AudioData.path in audio_analysis/io.py")]
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_width: u16,
    pub frames: Vec<u8>,
}

impl AudioData {
    pub fn frame_count(&self) -> usize {
        let frame_size = usize::from(self.channels) * usize::from(self.sample_width);
        self.frames.len().checked_div(frame_size).unwrap_or(0)
    }

    pub fn duration_sec(&self) -> f64 {
        self.frame_count() as f64 / f64::from(self.sample_rate)
    }
}

pub fn audio_error(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

/// Normalize a path string the way `Path(raw).expanduser()` does on POSIX.
pub fn expand_and_normalize_path(raw: &str) -> Result<PathBuf, Stop> {
    let expanded = expanduser(raw)?;
    let normalized = pystr::path_str(&expanded.to_string_lossy());
    Ok(PathBuf::from(normalized))
}

pub fn require_existing_audio_path(raw: &str) -> Result<PathBuf, Stop> {
    let audio_path = expand_and_normalize_path(raw)?;
    if !audio_path.exists() {
        return Err(audio_error(
            format!("audio file not found: {}", audio_path.display()),
            "Pass an existing WAV/AIFF/FLAC path.",
        ));
    }
    if !audio_path.is_file() {
        return Err(audio_error(
            format!("audio path is not a file: {}", audio_path.display()),
            "Pass a render file path.",
        ));
    }
    Ok(audio_path)
}

#[derive(Clone, Copy, Debug)]
struct WavHeader {
    channels: u16,
    sample_rate: u32,
    sample_width: u16,
    data_offset: usize,
    data_size: usize,
}

fn parse_pcm_wav_header(bytes: &[u8], audio_path: &Path) -> Result<WavHeader, Stop> {
    let unsupported = || {
        audio_error(
            format!(
                "unsupported audio format for builtin analysis: {}",
                audio_path.display()
            ),
            "Use PCM WAV for deterministic offline analysis.",
        )
    };

    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(unsupported());
    }

    let mut fmt_channels: Option<u16> = None;
    let mut fmt_sample_rate: Option<u32> = None;
    let mut fmt_sample_width: Option<u16> = None;
    let mut data_chunk: Option<(usize, usize)> = None;

    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start.saturating_add(chunk_size).min(bytes.len());

        if chunk_id == b"fmt " {
            if chunk_size < 16 || payload_start + 16 > bytes.len() {
                return Err(unsupported());
            }
            let format_tag = u16::from_le_bytes([bytes[payload_start], bytes[payload_start + 1]]);
            if format_tag != 1 {
                return Err(unsupported());
            }
            let channels = u16::from_le_bytes([bytes[payload_start + 2], bytes[payload_start + 3]]);
            let sample_rate = u32::from_le_bytes([
                bytes[payload_start + 4],
                bytes[payload_start + 5],
                bytes[payload_start + 6],
                bytes[payload_start + 7],
            ]);
            let bits_per_sample =
                u16::from_le_bytes([bytes[payload_start + 14], bytes[payload_start + 15]]);
            let sample_width = bits_per_sample.div_ceil(8);
            fmt_channels = Some(channels);
            fmt_sample_rate = Some(sample_rate);
            fmt_sample_width = Some(sample_width);
        } else if chunk_id == b"data" {
            let (Some(ch), Some(sw)) = (fmt_channels, fmt_sample_width) else {
                return Err(unsupported());
            };
            if ch == 0 || sw == 0 {
                // Python's wave module rejects these in the fmt chunk ("bad # of channels").
                return Err(unsupported());
            }
            data_chunk = Some((payload_start, payload_end - payload_start));
            break;
        }

        // RIFF chunks are word-aligned (padded to an even byte boundary).
        let step = chunk_size + (chunk_size & 1);
        let Some(next) = payload_start.checked_add(step) else {
            return Err(unsupported());
        };
        pos = next;
    }

    let (Some(channels), Some(sample_rate), Some(sample_width), Some((data_offset, data_size))) =
        (fmt_channels, fmt_sample_rate, fmt_sample_width, data_chunk)
    else {
        return Err(unsupported());
    };

    Ok(WavHeader {
        channels,
        sample_rate,
        sample_width,
        data_offset,
        data_size,
    })
}

/// Read a PCM WAV file's duration from its header without retaining sample frames.
#[allow(dead_code)]
pub fn wav_duration_sec(raw_path: &str) -> Result<f64, Stop> {
    let audio_path = require_existing_audio_path(raw_path)?;
    let bytes = fs::read(&audio_path).map_err(|_| Stop::Fallback)?;
    let header = parse_pcm_wav_header(&bytes, &audio_path)?;
    if header.sample_rate == 0 {
        return Err(Stop::Fallback);
    }
    let frame_size = usize::from(header.channels) * usize::from(header.sample_width);
    let nframes = header.data_size / frame_size;
    Ok(nframes as f64 / f64::from(header.sample_rate))
}

pub fn read_wav(raw_path: &str) -> Result<AudioData, Stop> {
    let audio_path = require_existing_audio_path(raw_path)?;
    let bytes = fs::read(&audio_path).map_err(|_| Stop::Fallback)?;
    let header = parse_pcm_wav_header(&bytes, &audio_path)?;

    if !(1..=4).contains(&header.sample_width) {
        return Err(audio_error(
            format!("unsupported sample width: {}", header.sample_width),
            "Use 8/16/24/32-bit PCM WAV.",
        ));
    }
    if header.sample_rate == 0 {
        return Err(Stop::Fallback);
    }

    let frame_size = usize::from(header.channels) * usize::from(header.sample_width);
    let nframes = header.data_size / frame_size;
    let byte_len = nframes * frame_size;
    let frames = bytes[header.data_offset..header.data_offset + byte_len].to_vec();

    Ok(AudioData {
        path: audio_path,
        sample_rate: header.sample_rate,
        channels: header.channels,
        sample_width: header.sample_width,
        frames,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_pcm_wav(sample_rate: u32, channels: u16, bits: u16, pcm: &[u8]) -> Vec<u8> {
        let block_align = channels * (bits / 8);
        let byte_rate = sample_rate * u32::from(block_align);
        let data_len = pcm.len() as u32;
        let riff_len = 36 + data_len;
        let mut out = Vec::with_capacity(44 + pcm.len());
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_len.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(pcm);
        out
    }

    #[test]
    fn parses_valid_pcm_wav_and_rejects_float_wav() {
        let dir = std::env::temp_dir().join(format!("ableton_io_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("ok.wav");
        let pcm = vec![0u8; 44100 * 2 * 2];
        fs::write(&wav_path, build_pcm_wav(44100, 2, 16, &pcm)).unwrap();

        let data = read_wav(wav_path.to_str().unwrap()).ok().unwrap();
        assert_eq!(data.sample_rate, 44100);
        assert_eq!(data.channels, 2);
        assert_eq!(data.sample_width, 2);
        assert_eq!(data.frame_count(), 44100);
        assert!((data.duration_sec() - 1.0).abs() < 1e-9);
        assert!((wav_duration_sec(wav_path.to_str().unwrap()).ok().unwrap() - 1.0).abs() < 1e-9);

        let float_path = dir.join("float.wav");
        let mut bad = build_pcm_wav(44100, 1, 32, &[]);
        bad[20] = 3; // WAVE_FORMAT_IEEE_FLOAT
        fs::write(&float_path, bad).unwrap();
        assert!(matches!(
            read_wav(float_path.to_str().unwrap()),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT" && e.message.contains("unsupported audio format")
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_fmt_chunks_and_zero_channels_are_unsupported() {
        let is_unsupported = |bytes: &[u8]| {
            matches!(
                parse_pcm_wav_header(bytes, Path::new("x.wav")),
                Err(Stop::Error(e)) if e.message.starts_with("unsupported audio format")
            )
        };
        let good = build_pcm_wav(44100, 1, 16, &[]);
        for fmt_len in [14usize, 15] {
            // The file ends inside the fmt chunk, so the bits-per-sample field is missing.
            let mut short = good[..20 + fmt_len].to_vec();
            short[16] = fmt_len as u8;
            assert!(is_unsupported(&short), "{fmt_len}");
            // The chunk claims 16 bytes but the file is cut.
            assert!(is_unsupported(&good[..20 + fmt_len]), "{fmt_len}");
        }
        assert!(is_unsupported(&build_pcm_wav(44100, 0, 16, &[0; 8])));
        assert!(is_unsupported(&build_pcm_wav(44100, 1, 0, &[0; 8])));
    }
}
