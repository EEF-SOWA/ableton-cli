//! The Rust port of `onset_candidates` in `src/ableton_cli/audio_analysis/transient.py`.

#![forbid(unsafe_code)]

/// Port of `onset_candidates` (`src/ableton_cli/audio_analysis/transient.py:105`).
#[expect(clippy::too_many_arguments, reason = "mirrors the Python signature")]
pub fn onset_candidates(
    frames: Vec<u8>,
    channels: i64,
    sample_width: i64,
    sample_rate: i64,
    bpm: f64,
    window_ms: f64,
    hop_ms: f64,
    smooth_hops: i64,
    local_window_ms: f64,
    threshold_scale: f64,
) -> Result<(f64, Vec<(f64, f64)>), String> {
    if !(1..=0xFFFF).contains(&channels) || !(1..=4).contains(&sample_width) || sample_rate <= 0 {
        return Err(format!(
            "ValueError: unsupported PCM layout: channels={channels}, \
             sample_width={sample_width}, sample_rate={sample_rate}"
        ));
    }
    let channels = channels as usize;
    let energy = frame_energy(&frames, channels, sample_width as usize);
    let envelope = rms_envelope(&energy, channels, sample_rate, window_ms, hop_ms)?;
    let flux = positive_flux(&smooth(envelope, smooth_hops));
    let peaks = detect_peaks(
        &energy,
        &flux,
        sample_rate,
        bpm,
        hop_ms,
        local_window_ms,
        threshold_scale,
    )?;
    let flux_peak = flux.iter().copied().reduce(py_max).unwrap_or(0.0);
    Ok((flux_peak, peaks))
}

/// Each frame's `sum(channel[index] * channel[index] for channel in samples)`; the envelope and
/// the peak refinement both read it, so it is computed once.
fn frame_energy(frames: &[u8], channels: usize, sample_width: usize) -> Vec<f64> {
    frames
        .chunks_exact(channels * sample_width)
        .map(|frame| {
            py_sum(frame.chunks_exact(sample_width).map(|raw| {
                let sample = decode_pcm(raw);
                sample * sample
            }))
        })
        .collect()
}

fn decode_pcm(raw: &[u8]) -> f64 {
    match *raw {
        [byte] => (f64::from(byte) - 128.0) / 128.0,
        [b0, b1] => f64::from(i16::from_le_bytes([b0, b1])) / 32768.0,
        // The low zero byte and the arithmetic shift sign-extend the 24-bit sample.
        [b0, b1, b2] => f64::from(i32::from_le_bytes([0, b0, b1, b2]) >> 8) / 8388608.0,
        [b0, b1, b2, b3] => f64::from(i32::from_le_bytes([b0, b1, b2, b3])) / 2147483648.0,
        // INFALLIBLE: onset_candidates accepts only sample widths 1 to 4.
        _ => 0.0,
    }
}

fn rms_envelope(
    energy: &[f64],
    channels: usize,
    sample_rate: i64,
    window_ms: f64,
    hop_ms: f64,
) -> Result<Vec<f64>, String> {
    let frame_count = energy.len();
    if frame_count == 0 {
        return Ok(Vec::new());
    }
    let window = samples_for(sample_rate, window_ms)?;
    let hop = samples_for(sample_rate, hop_ms)?;
    let half_window = window / 2;
    let mut envelope = Vec::with_capacity(frame_count / hop + 1);
    for center in (0..frame_count).step_by(hop) {
        let start = center.saturating_sub(half_window);
        let end = frame_count.min(start.saturating_add(window));
        let count = (end - start).max(1);
        // Plain left-to-right adds, as the Python `energy += ...` loop does.
        let total = energy[start..end]
            .iter()
            .fold(0.0, |sum, value| sum + value);
        envelope.push((total / (count * channels) as f64).sqrt());
    }
    Ok(envelope)
}

fn smooth(values: Vec<f64>, width: i64) -> Vec<f64> {
    if width <= 1 || values.is_empty() {
        return values;
    }
    let radius = (width / 2) as usize;
    (0..values.len())
        .map(|index| {
            let start = index.saturating_sub(radius);
            let end = values
                .len()
                .min(index.saturating_add(radius).saturating_add(1));
            py_sum(values[start..end].iter().copied()) / (end - start) as f64
        })
        .collect()
}

fn positive_flux(envelope: &[f64]) -> Vec<f64> {
    if envelope.is_empty() {
        return Vec::new();
    }
    let mut flux = vec![0.0];
    flux.extend(
        envelope
            .windows(2)
            .map(|pair| py_max(0.0, pair[1] - pair[0])),
    );
    flux
}

fn detect_peaks(
    energy: &[f64],
    flux: &[f64],
    sample_rate: i64,
    bpm: f64,
    hop_ms: f64,
    local_window_ms: f64,
    threshold_scale: f64,
) -> Result<Vec<(f64, f64)>, String> {
    if flux.len() < 3 {
        return Ok(Vec::new());
    }
    let hop = samples_for(sample_rate, hop_ms)?;
    if hop_ms == 0.0 {
        return Err("ZeroDivisionError: float division by zero".to_string());
    }
    let local_radius = py_round(local_window_ms / hop_ms / 2.0)?.max(1) as usize;
    let mut peaks = Vec::new();
    for index in 1..flux.len() - 1 {
        let strength = flux[index];
        if strength <= 0.0 || strength < flux[index - 1] || strength < flux[index + 1] {
            continue;
        }
        let start = index.saturating_sub(local_radius);
        let end = flux
            .len()
            .min(index.saturating_add(local_radius).saturating_add(1));
        let local = &flux[start..end];
        let local_mean = py_sum(local.iter().copied()) / local.len() as f64;
        let local_peak = local.iter().copied().fold(local[0], py_max);
        let threshold = local_mean + ((local_peak - local_mean) / py_max(threshold_scale, 1.0));
        if strength < threshold {
            continue;
        }
        let sample_index = refine_peak_sample(energy, index * hop, hop * 4);
        let beat = sample_index as f64 / sample_rate as f64 * bpm / 60.0;
        peaks.push((beat, strength));
    }
    Ok(peaks)
}

/// The first loudest frame within `radius` of `estimate`, as Python's `max(range, key=...)`.
fn refine_peak_sample(energy: &[f64], estimate: usize, radius: usize) -> usize {
    let start = estimate.saturating_sub(radius);
    let end = energy.len().min(estimate + radius + 1);
    let mut loudest = start;
    for index in start + 1..end {
        if energy[index] > energy[loudest] {
            loudest = index;
        }
    }
    loudest
}

/// `max(1, int(round(sample_rate * ms / 1000.0)))`.
fn samples_for(sample_rate: i64, ms: f64) -> Result<usize, String> {
    Ok(py_round(sample_rate as f64 * ms / 1000.0)?.max(1) as usize)
}

/// Python's `int(round(x))`: halves to even, and an error for NaN and infinity.
fn py_round(x: f64) -> Result<i64, String> {
    if x.is_nan() {
        return Err("ValueError: cannot convert float NaN to integer".to_string());
    }
    if x.is_infinite() {
        return Err("OverflowError: cannot convert float infinity to integer".to_string());
    }
    // Saturates beyond i64 where Python keeps a big int; every caller clamps it to the frame count.
    Ok(x.round_ties_even() as i64)
}

/// Python's two-argument `max(a, b)`: `a` unless `b` compares greater (so a NaN `a` wins).
fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// CPython 3.12+ `sum()` of floats: Neumaier-compensated, starting from the int `0`.
fn py_sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut values = values.into_iter();
    let Some(first) = values.next() else {
        return 0.0;
    };
    let mut total = 0.0 + first;
    let mut compensation = 0.0;
    for value in values {
        let next = total + value;
        if total.abs() >= value.abs() {
            compensation += (total - next) + value;
        } else {
            compensation += (value - next) + total;
        }
        total = next;
    }
    if compensation != 0.0 && compensation.is_finite() {
        total += compensation;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_sum_compensates_like_cpython() {
        // Python 3.12+: sum([1e16, 1.0, -1e16]) == 1.0; naive left-to-right adds give 0.0.
        assert_eq!(py_sum([1e16, 1.0, -1e16]), 1.0);
        assert_eq!(py_sum([0.1, 0.2, 0.3]), 0.6);
        assert_eq!(py_sum([-0.0]).to_bits(), 0.0f64.to_bits());
    }

    #[test]
    fn decode_pcm_sign_extends_each_width() {
        assert_eq!(decode_pcm(&[0]), -1.0);
        assert_eq!(decode_pcm(&[0x00, 0x80]), -1.0);
        assert_eq!(decode_pcm(&[0xFF, 0xFF, 0xFF]), -1.0 / 8388608.0);
        assert_eq!(decode_pcm(&[0xFF, 0xFF, 0x7F]), 8388607.0 / 8388608.0);
        assert_eq!(decode_pcm(&[0x00, 0x00, 0x00, 0x80]), -1.0);
    }

    #[test]
    fn py_round_halves_to_even_and_rejects_non_finite() {
        assert_eq!(py_round(2.5), Ok(2));
        assert_eq!(py_round(3.5), Ok(4));
        assert!(py_round(f64::NAN).unwrap_err().starts_with("ValueError"));
        assert!(
            py_round(f64::INFINITY)
                .unwrap_err()
                .starts_with("OverflowError")
        );
    }

    #[test]
    fn rejects_layouts_outside_pcm_wav() {
        let error = onset_candidates(vec![], 0, 2, 44100, 120.0, 20.0, 5.0, 3, 120.0, 1.5);
        assert!(error.unwrap_err().starts_with("ValueError"));
    }

    #[test]
    fn refine_keeps_the_first_loudest_frame() {
        assert_eq!(refine_peak_sample(&[0.0, 2.0, 1.0, 2.0], 2, 2), 1);
    }
}
