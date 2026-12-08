//! Deterministic WAV synthesis from JSON/TOML specs, matching `src/ableton_cli/audio_synthesis.py`.

use std::f64::consts::PI;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::capabilities::sha256_hex;
use crate::errors::{AppError, Stop};
use crate::pystr;

use super::transient::round_digits;

const OSC_TYPES: &[&str] = &[
    "sine",
    "sine_sweep",
    "square",
    "saw",
    "triangle",
    "fm",
    "noise",
];

/// CPython MT19937 (`random.Random(seed)`), bit-exact with Python 3.x for integer seeds.
pub struct PyRandom {
    state: [u32; 624],
    index: usize,
}

impl PyRandom {
    const N: usize = 624;
    const M: usize = 397;
    const MATRIX_A: u32 = 0x9908_b0df;
    const UPPER_MASK: u32 = 0x8000_0000;
    const LOWER_MASK: u32 = 0x7fff_ffff;

    pub fn from_seed(seed: i64) -> Self {
        let abs_u64 = seed.unsigned_abs();
        let mut key = Vec::new();
        if abs_u64 == 0 {
            key.push(0u32);
        } else {
            let mut rem = abs_u64;
            while rem > 0 {
                key.push((rem & 0xFFFF_FFFF) as u32);
                rem >>= 32;
            }
        }
        let mut rng = Self {
            state: [0u32; Self::N],
            index: Self::N,
        };
        rng.init_by_array(&key);
        rng
    }

    fn init_genrand(&mut self, s: u32) {
        self.state[0] = s;
        for mti in 1..Self::N {
            let prev = self.state[mti - 1];
            self.state[mti] = 1_812_433_253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(mti as u32);
        }
        self.index = Self::N;
    }

    fn init_by_array(&mut self, init_key: &[u32]) {
        self.init_genrand(19_650_218u32);
        let mut i = 1usize;
        let mut j = 0usize;
        let mut k = Self::N.max(init_key.len());
        while k > 0 {
            let prev = self.state[i - 1];
            self.state[i] = (self.state[i] ^ (prev ^ (prev >> 30)).wrapping_mul(1_664_525u32))
                .wrapping_add(init_key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= Self::N {
                self.state[0] = self.state[Self::N - 1];
                i = 1;
            }
            if j >= init_key.len() {
                j = 0;
            }
            k -= 1;
        }
        for _ in 0..(Self::N - 1) {
            let prev = self.state[i - 1];
            self.state[i] = (self.state[i] ^ (prev ^ (prev >> 30)).wrapping_mul(1_566_083_941u32))
                .wrapping_sub(i as u32);
            i += 1;
            if i >= Self::N {
                self.state[0] = self.state[Self::N - 1];
                i = 1;
            }
        }
        self.state[0] = 0x8000_0000u32;
    }

    fn genrand_u32(&mut self) -> u32 {
        let mag01 = [0u32, Self::MATRIX_A];
        if self.index >= Self::N {
            for kk in 0..(Self::N - Self::M) {
                let y =
                    (self.state[kk] & Self::UPPER_MASK) | (self.state[kk + 1] & Self::LOWER_MASK);
                self.state[kk] = self.state[kk + Self::M] ^ (y >> 1) ^ mag01[(y & 1) as usize];
            }
            for kk in (Self::N - Self::M)..(Self::N - 1) {
                let y =
                    (self.state[kk] & Self::UPPER_MASK) | (self.state[kk + 1] & Self::LOWER_MASK);
                self.state[kk] =
                    self.state[kk + Self::M - Self::N] ^ (y >> 1) ^ mag01[(y & 1) as usize];
            }
            let y =
                (self.state[Self::N - 1] & Self::UPPER_MASK) | (self.state[0] & Self::LOWER_MASK);
            self.state[Self::N - 1] = self.state[Self::M - 1] ^ (y >> 1) ^ mag01[(y & 1) as usize];
            self.index = 0;
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680u32;
        y ^= (y << 15) & 0xefc6_0000u32;
        y ^= y >> 18;
        y
    }

    pub fn random(&mut self) -> f64 {
        let a = f64::from(self.genrand_u32() >> 5);
        let b = f64::from(self.genrand_u32() >> 6);
        (a * 67_108_864.0 + b) * (1.0 / 9_007_199_254_740_992.0)
    }

    pub fn uniform(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.random()
    }
}

fn synth_error(message: impl Into<String>) -> Stop {
    AppError::invalid_argument(message, "Check --spec and --out.").into()
}

fn toml_to_json(val: toml::Value) -> Option<Value> {
    match val {
        toml::Value::String(s) => Some(Value::String(s)),
        toml::Value::Integer(i) => Some(Value::Number(i.into())),
        toml::Value::Float(f) => serde_json::Number::from_f64(f).map(Value::Number),
        toml::Value::Boolean(b) => Some(Value::Bool(b)),
        toml::Value::Array(arr) => arr
            .into_iter()
            .map(toml_to_json)
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        toml::Value::Table(tbl) => {
            let mut map = Map::new();
            for (k, v) in tbl {
                map.insert(k, toml_to_json(v)?);
            }
            Some(Value::Object(map))
        }
        toml::Value::Datetime(_) => None,
    }
}

pub fn load_audio_spec(raw_path: &str) -> Result<Map<String, Value>, Stop> {
    let norm_path = pystr::path_str(raw_path);
    let bytes = fs::read(&norm_path)
        .map_err(|_| synth_error(format!("spec file could not be read: {norm_path}")))?;
    let raw = String::from_utf8(bytes)
        .map_err(|err| synth_error(format!("invalid spec {norm_path}: {err}")))?;
    let is_toml = Path::new(&norm_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
    let payload = if is_toml {
        let parsed: toml::Value = toml::from_str(&raw)
            .map_err(|err| synth_error(format!("invalid spec {norm_path}: {err}")))?;
        toml_to_json(parsed).ok_or(Stop::Fallback)?
    } else {
        serde_json::from_str::<Value>(&raw)
            .map_err(|err| synth_error(format!("invalid spec {norm_path}: {err}")))?
    };

    match payload {
        Value::Object(map) => Ok(map),
        _ => Err(synth_error("audio spec must decode to an object")),
    }
}

fn spec_int(map: &Map<String, Value>, key: &str, default: i64) -> Result<i64, Stop> {
    match map.get(key) {
        None => Ok(default),
        Some(Value::Null) => Err(Stop::Fallback),
        Some(Value::Bool(b)) => Ok(i64::from(*b)),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(f) = n.as_f64() {
                Ok(f as i64)
            } else {
                Err(Stop::Fallback)
            }
        }
        Some(_) => Err(Stop::Fallback),
    }
}

fn spec_float(map: &Map<String, Value>, key: &str, default: f64) -> Result<f64, Stop> {
    match map.get(key) {
        None => Ok(default),
        Some(Value::Null) => Err(Stop::Fallback),
        Some(Value::Bool(b)) => Ok(if *b { 1.0 } else { 0.0 }),
        Some(Value::Number(n)) => n.as_f64().ok_or(Stop::Fallback),
        Some(_) => Err(Stop::Fallback),
    }
}

fn value_as_float(val: &Value) -> Result<f64, Stop> {
    match val {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or(Stop::Fallback),
        _ => Err(Stop::Fallback),
    }
}

struct LayerSettings {
    kind: String,
    f_start: f64,
    f_end: f64,
    attack: f64,
    decay: f64,
    sustain: f64,
    release: f64,
    drive: f64,
    drive_norm: f64,
    gain: f64,
    mod_ratio: f64,
    mod_index: f64,
    alpha: Option<f64>,
}

fn layer_freqs(layer: &Map<String, Value>) -> Result<(f64, f64), Stop> {
    match layer.get("freq") {
        None => Ok((440.0, 440.0)),
        Some(Value::Array(arr)) => {
            if arr.len() != 2 {
                return Err(synth_error("freq sweep must be [start_hz, end_hz]"));
            }
            Ok((value_as_float(&arr[0])?, value_as_float(&arr[1])?))
        }
        Some(other) => {
            let val = value_as_float(other)?;
            Ok((val, val))
        }
    }
}

fn lowpass_alpha(layer: &Map<String, Value>, sample_rate: i64) -> Result<Option<f64>, Stop> {
    match layer.get("lowpass_hz") {
        None | Some(Value::Null) => Ok(None),
        Some(other) => {
            let hz = value_as_float(other)?;
            let rc = 1.0 / (2.0 * PI * hz.max(1.0));
            let dt = 1.0 / sample_rate as f64;
            Ok(Some(dt / (rc + dt)))
        }
    }
}

fn layer_settings(
    layer: &Map<String, Value>,
    duration_sec: f64,
    sample_rate: i64,
) -> Result<LayerSettings, Stop> {
    let kind = match layer.get("type") {
        None => "sine".to_string(),
        Some(Value::String(s)) => s.to_ascii_lowercase(),
        Some(_) => return Err(Stop::Fallback),
    };
    if !OSC_TYPES.contains(&kind.as_str()) {
        return Err(synth_error(format!(
            "unsupported oscillator type: {}",
            pystr::repr_str(&kind)
        )));
    }
    let (f_start, f_end) = layer_freqs(layer)?;
    let drive = spec_float(layer, "drive", 0.0)?;
    let drive_norm = if drive > 0.0 {
        (1.0 + drive * 4.0).tanh()
    } else {
        1.0
    };
    Ok(LayerSettings {
        kind,
        f_start,
        f_end,
        attack: spec_float(layer, "attack", 0.002)?,
        decay: spec_float(layer, "decay", duration_sec)?,
        sustain: spec_float(layer, "sustain", 0.0)?,
        release: spec_float(layer, "release", (0.02_f64).min(duration_sec * 0.25))?,
        drive,
        drive_norm,
        gain: spec_float(layer, "gain", 1.0)?,
        mod_ratio: spec_float(layer, "mod_ratio", 2.0)?,
        mod_index: spec_float(layer, "mod_index", 1.0)?,
        alpha: lowpass_alpha(layer, sample_rate)?,
    })
}

fn envelope(t: f64, duration: f64, cfg: &LayerSettings) -> f64 {
    if cfg.attack > 0.0 && t < cfg.attack {
        return t / cfg.attack;
    }
    let rel_start = (duration - cfg.release).max(0.0);
    if cfg.release > 0.0 && t >= rel_start {
        let rem = ((duration - t) / cfg.release).max(0.0);
        let base = if cfg.decay <= 0.0 {
            cfg.sustain
        } else {
            cfg.sustain
                + (1.0 - cfg.sustain) * (-(rel_start - cfg.attack).max(0.0) / cfg.decay * 3.0).exp()
        };
        return base * rem;
    }
    if cfg.decay <= 0.0 {
        return 1.0;
    }
    let elapsed = (t - cfg.attack).max(0.0);
    cfg.sustain + (1.0 - cfg.sustain) * (-elapsed / cfg.decay * 3.0).exp()
}

fn osc_sample(kind: &str, phase: f64, mod_phase: f64, mod_index: f64, rng: &mut PyRandom) -> f64 {
    match kind {
        "sine" | "sine_sweep" => (2.0 * PI * phase).sin(),
        "square" => {
            if phase.rem_euclid(1.0) < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        "saw" => 2.0 * phase.rem_euclid(1.0) - 1.0,
        "triangle" => {
            let p = phase.rem_euclid(1.0);
            if p < 0.5 {
                4.0 * p - 1.0
            } else {
                3.0 - 4.0 * p
            }
        }
        "fm" => (2.0 * PI * phase + mod_index * (2.0 * PI * mod_phase).sin()).sin(),
        "noise" => rng.uniform(-1.0, 1.0),
        _ => 0.0,
    }
}

fn inst_freq(kind: &str, f_start: f64, f_end: f64, frac: f64) -> f64 {
    if kind == "sine_sweep" && f_start > 0.0 && f_end > 0.0 {
        f_start * (f_end / f_start).powf(frac)
    } else {
        f_start + (f_end - f_start) * frac
    }
}

fn shape_sample(
    mut raw: f64,
    t: f64,
    duration_sec: f64,
    cfg: &LayerSettings,
    mut lp_prev: f64,
) -> (f64, f64) {
    if let Some(alpha) = cfg.alpha {
        lp_prev += alpha * (raw - lp_prev);
        raw = lp_prev;
    }
    let env = envelope(t, duration_sec, cfg);
    let mut sample = raw * env;
    if cfg.drive > 0.0 {
        sample = (sample * (1.0 + cfg.drive * 4.0)).tanh() / cfg.drive_norm;
    }
    (sample * cfg.gain, lp_prev)
}

fn render_layer(
    layer: &Map<String, Value>,
    frames: usize,
    sample_rate: i64,
    duration_sec: f64,
    rng: &mut PyRandom,
) -> Result<Vec<f64>, Stop> {
    let cfg = layer_settings(layer, duration_sec, sample_rate)?;
    let mut out = vec![0.0; frames];
    let mut phase = 0.0_f64;
    let mut mod_phase = 0.0_f64;
    let mut lp_prev = 0.0_f64;
    let denom = frames.saturating_sub(1).max(1) as f64;
    let sr = sample_rate as f64;

    for (idx, slot) in out.iter_mut().enumerate() {
        let freq = inst_freq(&cfg.kind, cfg.f_start, cfg.f_end, idx as f64 / denom);
        let raw = osc_sample(&cfg.kind, phase, mod_phase, cfg.mod_index, rng);
        phase += freq / sr;
        mod_phase += (freq * cfg.mod_ratio) / sr;
        let (shaped, next_lp) = shape_sample(raw, idx as f64 / sr, duration_sec, &cfg, lp_prev);
        *slot = shaped;
        lp_prev = next_lp;
    }
    Ok(out)
}

fn write_mono_wav_16(out_path: &Path, mix: &[f64], sample_rate: i64) -> Result<String, Stop> {
    let mut pcm = Vec::with_capacity(mix.len() * 2);
    for &sample in mix {
        let clamped = sample.clamp(-1.0, 1.0);
        let quantized = (clamped * 32767.0).round_ties_even() as i16;
        pcm.extend_from_slice(&quantized.to_le_bytes());
    }

    let data_len = u32::try_from(pcm.len()).map_err(|_| Stop::Fallback)?;
    let riff_len = 36u32.checked_add(data_len).ok_or(Stop::Fallback)?;
    let sr = u32::try_from(sample_rate).map_err(|_| Stop::Fallback)?;

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sr.to_le_bytes());
    wav.extend_from_slice(&(sr * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block_align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits_per_sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);

    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(err) = fs::create_dir_all(parent)
    {
        if err.kind() == ErrorKind::PermissionDenied {
            return Err(Stop::Fallback);
        }
        return Err(crate::remote::internal_error());
    }
    fs::write(out_path, &wav).map_err(|_| crate::remote::internal_error())?;
    Ok(sha256_hex(&wav))
}

pub fn render_audio_spec(
    spec: &Map<String, Value>,
    raw_out_path: &str,
    seed: Option<i64>,
) -> Result<Map<String, Value>, Stop> {
    let sample_rate = spec_int(spec, "sample_rate", 44_100)?;
    let duration_sec = spec_float(spec, "duration_sec", 0.5)?;
    if !(8_000..=192_000).contains(&sample_rate) {
        return Err(synth_error(format!(
            "sample_rate out of range: {sample_rate}"
        )));
    }
    if !(duration_sec > 0.0 && duration_sec <= 60.0) {
        return Err(synth_error(format!(
            "duration_sec must be in (0, 60], got {}",
            pystr::format_py_float(duration_sec)
        )));
    }

    let single_layer;
    let layers: &[Value] = match spec.get("layers") {
        None | Some(Value::Null) => {
            single_layer = [Value::Object(spec.clone())];
            &single_layer
        }
        Some(Value::Array(arr)) if !arr.is_empty() => arr.as_slice(),
        Some(_) => return Err(synth_error("layers must be a non-empty array")),
    };

    let frames = (sample_rate as f64 * duration_sec).round_ties_even() as usize;
    let eff_seed = match seed {
        Some(s) => s,
        None => spec_int(spec, "seed", 0)?,
    };

    let mut rng = PyRandom::from_seed(eff_seed);
    let mut mix = vec![0.0_f64; frames];
    for layer in layers {
        let Some(layer_obj) = layer.as_object() else {
            return Err(synth_error("each synthesis layer must be an object"));
        };
        let buf = render_layer(layer_obj, frames, sample_rate, duration_sec, &mut rng)?;
        for (idx, val) in buf.into_iter().enumerate() {
            mix[idx] += val;
        }
    }

    let mut peak = mix.iter().map(|s| s.abs()).fold(0.0_f64, f64::max);
    if let Some(norm_val) = spec.get("normalize_peak").filter(|v| !v.is_null()) {
        let norm = value_as_float(norm_val)?;
        if peak > 0.0 {
            let scale = norm / peak;
            for sample in &mut mix {
                *sample *= scale;
            }
            peak = norm;
        }
    }

    let norm_out = pystr::path_str(raw_out_path);
    let sha256 = write_mono_wav_16(Path::new(&norm_out), &mix, sample_rate)?;

    let mut result = Map::new();
    result.insert("out".into(), json!(norm_out));
    result.insert("sample_rate".into(), json!(sample_rate));
    result.insert("channels".into(), json!(1));
    result.insert("frames".into(), json!(frames));
    result.insert("duration_sec".into(), json!(duration_sec));
    result.insert("peak".into(), json!(round_digits(peak, 6)));
    result.insert("seed".into(), json!(eff_seed));
    result.insert("sha256".into(), json!(sha256));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_random_matches_cpython_mt19937() {
        // Verified against Python 3: random.Random(42).uniform(-1.0, 1.0)
        // First 3 values for seed=42:
        let mut rng = PyRandom::from_seed(42);
        let u0 = rng.uniform(-1.0, 1.0);
        let u1 = rng.uniform(-1.0, 1.0);
        assert!((u0 - 0.2788535969157675).abs() < 1e-15, "u0={u0}");
        assert!((u1 - (-0.9499784895546661)).abs() < 1e-15, "u1={u1}");

        let mut rng0 = PyRandom::from_seed(0);
        let z0 = rng0.uniform(-1.0, 1.0);
        assert!((z0 - 0.6888437030500961).abs() < 1e-15, "z0={z0}");
    }

    #[test]
    fn renders_deterministic_wav_from_toml_spec() {
        let dir = std::env::temp_dir().join(format!("ableton_synth_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let spec_path = dir.join("snare.toml");
        fs::write(
            &spec_path,
            "type = \"fm\"\nfreq = 180.0\nmod_ratio = 1.5\nmod_index = 2.0\nduration_sec = 0.2\n",
        )
        .unwrap();
        let out1 = dir.join("a.wav");
        let out2 = dir.join("b.wav");
        let spec = load_audio_spec(spec_path.to_str().unwrap()).ok().unwrap();
        let r1 = render_audio_spec(&spec, out1.to_str().unwrap(), Some(7))
            .ok()
            .unwrap();
        let r2 = render_audio_spec(&spec, out2.to_str().unwrap(), Some(7))
            .ok()
            .unwrap();
        assert_eq!(r1["sha256"], r2["sha256"]);
        assert_eq!(r1["frames"], json!(8820));
        let _ = fs::remove_dir_all(&dir);
    }
}
