"""Pure Python WAV synthesis from declarative JSON/TOML specs.

Zero external dependencies; deterministic when seeded.
"""

from __future__ import annotations

import hashlib
import json
import math
import random
import struct
import tomllib
import wave
from pathlib import Path
from typing import Any

_OSC_TYPES = frozenset({"sine", "sine_sweep", "square", "saw", "triangle", "fm", "noise"})


class AudioSynthesisError(ValueError):
    """Raised when an audio synthesis spec is invalid or cannot be rendered."""


def load_audio_spec(path: Path) -> dict[str, Any]:
    try:
        raw = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        raise AudioSynthesisError(f"spec file could not be read: {path}") from exc
    suffix = path.suffix.lower()
    try:
        payload = tomllib.loads(raw) if suffix == ".toml" else json.loads(raw)
    except (ValueError, tomllib.TOMLDecodeError) as exc:
        raise AudioSynthesisError(f"invalid spec {path}: {exc}") from exc
    if not isinstance(payload, dict):
        raise AudioSynthesisError("audio spec must decode to an object")
    return payload


def _number(value: object, name: str) -> float:
    try:
        number = float(value)  # type: ignore[arg-type]
    except (TypeError, ValueError, OverflowError) as exc:
        raise AudioSynthesisError(f"{name} must be a number, got {value!r}") from exc
    if not math.isfinite(number):
        raise AudioSynthesisError(f"{name} must be finite, got {value!r}")
    return number


def _seed(value: Any) -> int:
    # Not through float: integers above 2**53 would collide.
    try:
        if isinstance(value, bool):
            raise TypeError("bool is not a seed")
        return int(value)
    except (TypeError, ValueError, OverflowError) as exc:
        raise AudioSynthesisError(f"seed must be an integer, got {value!r}") from exc


def _envelope(
    t: float, *, duration: float, attack: float, decay: float, sustain: float, release: float
) -> float:
    if attack > 0 and t < attack:
        return t / attack
    rel_start = max(0.0, duration - release)
    if release > 0 and t >= rel_start:
        rem = max(0.0, (duration - t) / release)
        if decay <= 0:
            base = sustain
        else:
            base = sustain + (1.0 - sustain) * math.exp(-max(0.0, rel_start - attack) / decay * 3.0)
        return base * rem
    if decay <= 0:
        return 1.0
    elapsed = max(0.0, t - attack)
    return sustain + (1.0 - sustain) * math.exp(-elapsed / decay * 3.0)


def _osc_sample(
    kind: str,
    *,
    phase: float,
    mod_phase: float,
    mod_index: float,
    rng: random.Random,
) -> float:
    if kind in {"sine", "sine_sweep"}:
        return math.sin(2.0 * math.pi * phase)
    if kind == "square":
        return 1.0 if (phase % 1.0) < 0.5 else -1.0
    if kind == "saw":
        return 2.0 * (phase % 1.0) - 1.0
    if kind == "triangle":
        p = phase % 1.0
        return 4.0 * p - 1.0 if p < 0.5 else 3.0 - 4.0 * p
    if kind == "fm":
        return math.sin(2.0 * math.pi * phase + mod_index * math.sin(2.0 * math.pi * mod_phase))
    if kind == "noise":
        return rng.uniform(-1.0, 1.0)
    raise AudioSynthesisError(f"unsupported oscillator type: {kind!r}")


def _layer_freqs(layer: dict[str, Any]) -> tuple[float, float]:
    freq_raw = layer.get("freq", 440.0)
    if isinstance(freq_raw, list):
        if len(freq_raw) != 2:
            raise AudioSynthesisError("freq sweep must be [start_hz, end_hz]")
        return _number(freq_raw[0], "freq"), _number(freq_raw[1], "freq")
    val = _number(freq_raw, "freq")
    return val, val


def _lowpass_alpha(lowpass_hz: object, sample_rate: int) -> float | None:
    if lowpass_hz is None:
        return None
    rc = 1.0 / (2.0 * math.pi * max(1.0, _number(lowpass_hz, "lowpass_hz")))
    dt = 1.0 / sample_rate
    return dt / (rc + dt)


def _inst_freq(kind: str, f_start: float, f_end: float, frac: float) -> float:
    if kind == "sine_sweep" and f_start > 0 and f_end > 0:
        return f_start * ((f_end / f_start) ** frac)
    return f_start + (f_end - f_start) * frac


def _layer_settings(layer: dict[str, Any], duration_sec: float, sample_rate: int) -> dict[str, Any]:
    kind = str(layer.get("type", "sine")).lower()
    if kind not in _OSC_TYPES:
        raise AudioSynthesisError(f"unsupported oscillator type: {kind!r}")
    f_start, f_end = _layer_freqs(layer)

    def number(name: str, default: float) -> float:
        return _number(layer.get(name, default), name)

    drive = number("drive", 0.0)
    return {
        "kind": kind,
        "f_start": f_start,
        "f_end": f_end,
        "attack": number("attack", 0.002),
        "decay": number("decay", duration_sec),
        "sustain": number("sustain", 0.0),
        "release": number("release", min(0.02, duration_sec * 0.25)),
        "drive": drive,
        "drive_norm": math.tanh(1.0 + drive * 4.0) if drive > 0.0 else 1.0,
        "gain": number("gain", 1.0),
        "mod_ratio": number("mod_ratio", 2.0),
        "mod_index": number("mod_index", 1.0),
        "alpha": _lowpass_alpha(layer.get("lowpass_hz"), sample_rate),
    }


def _shape_sample(
    raw: float,
    *,
    t: float,
    duration_sec: float,
    cfg: dict[str, Any],
    lp_prev: float,
) -> tuple[float, float]:
    alpha = cfg["alpha"]
    if alpha is not None:
        lp_prev = lp_prev + alpha * (raw - lp_prev)
        raw = lp_prev
    env = _envelope(
        t,
        duration=duration_sec,
        attack=cfg["attack"],
        decay=cfg["decay"],
        sustain=cfg["sustain"],
        release=cfg["release"],
    )
    sample = raw * env
    drive = cfg["drive"]
    if drive > 0.0:
        sample = math.tanh(sample * (1.0 + drive * 4.0)) / cfg["drive_norm"]
    return sample * cfg["gain"], lp_prev


def _render_layer(
    layer: dict[str, Any],
    *,
    frames: int,
    sample_rate: int,
    duration_sec: float,
    rng: random.Random,
) -> list[float]:
    cfg = _layer_settings(layer, duration_sec, sample_rate)
    out = [0.0] * frames
    phase = mod_phase = lp_prev = 0.0
    for idx in range(frames):
        freq = _inst_freq(cfg["kind"], cfg["f_start"], cfg["f_end"], idx / max(1, frames - 1))
        raw = _osc_sample(
            cfg["kind"], phase=phase, mod_phase=mod_phase, mod_index=cfg["mod_index"], rng=rng
        )
        phase += freq / sample_rate
        mod_phase += (freq * cfg["mod_ratio"]) / sample_rate
        out[idx], lp_prev = _shape_sample(
            raw,
            t=idx / sample_rate,
            duration_sec=duration_sec,
            cfg=cfg,
            lp_prev=lp_prev,
        )
    return out


def _mix_layers(
    layers: list[Any], *, frames: int, sample_rate: int, duration_sec: float, rng: random.Random
) -> list[float]:
    mix = [0.0] * frames
    for layer in layers:
        if not isinstance(layer, dict):
            raise AudioSynthesisError("each synthesis layer must be an object")
        buf = _render_layer(
            layer, frames=frames, sample_rate=sample_rate, duration_sec=duration_sec, rng=rng
        )
        for idx in range(frames):
            mix[idx] += buf[idx]
    return mix


def _write_wav(out_path: Path, mix: list[float], sample_rate: int) -> str:
    pcm = bytearray()
    for sample in mix:
        clamped = max(-1.0, min(1.0, sample))
        pcm.extend(struct.pack("<h", int(round(clamped * 32767.0))))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(out_path), "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(sample_rate)
        handle.writeframes(bytes(pcm))
    return hashlib.sha256(out_path.read_bytes()).hexdigest()


def _validate_render_spec(spec: dict[str, Any]) -> tuple[int, float, int, list[Any]]:
    sample_rate = int(_number(spec.get("sample_rate", 44100), "sample_rate"))
    duration_sec = _number(spec.get("duration_sec", 0.5), "duration_sec")
    if sample_rate < 8000 or sample_rate > 192000:
        raise AudioSynthesisError(f"sample_rate out of range: {sample_rate}")
    if duration_sec <= 0 or duration_sec > 60.0:
        raise AudioSynthesisError(f"duration_sec must be in (0, 60], got {duration_sec}")
    layers = spec.get("layers")
    if layers is None:
        layers = [spec]
    if not isinstance(layers, list) or not layers:
        raise AudioSynthesisError("layers must be a non-empty array")
    return sample_rate, duration_sec, int(round(sample_rate * duration_sec)), layers


def render_audio_spec(
    spec: dict[str, Any],
    *,
    out_path: Path,
    seed: int | None = None,
) -> dict[str, Any]:
    """Render a synthesis spec dict to a 16-bit mono WAV file."""
    sample_rate, duration_sec, frames, layers = _validate_render_spec(spec)
    eff_seed = seed if seed is not None else _seed(spec.get("seed", 0))
    norm = spec.get("normalize_peak")
    if norm is not None:
        norm = _number(norm, "normalize_peak")
    try:
        mix = _mix_layers(
            layers,
            frames=frames,
            sample_rate=sample_rate,
            duration_sec=duration_sec,
            rng=random.Random(eff_seed),
        )
    except AudioSynthesisError:
        raise
    except (ValueError, OverflowError) as exc:
        raise AudioSynthesisError(f"spec values are too large to render: {exc}") from exc
    if not all(math.isfinite(sample) for sample in mix):
        raise AudioSynthesisError("spec values are too large to render")
    peak = max((abs(s) for s in mix), default=0.0)
    if norm is not None and peak > 0.0:
        scale = norm / peak
        mix = [s * scale for s in mix]
        peak = norm
    return {
        "out": str(out_path),
        "sample_rate": sample_rate,
        "channels": 1,
        "frames": frames,
        "duration_sec": duration_sec,
        "peak": round(peak, 6),
        "seed": eff_seed,
        "sha256": _write_wav(out_path, mix, sample_rate),
    }
