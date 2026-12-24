from __future__ import annotations

from typing import Any

SUPPORTED_EFFECT_TYPES: tuple[str, ...] = (
    "eq8",
    "limiter",
    "compressor",
    "auto_filter",
    "reverb",
    "utility",
    "roar",
    "hybrid_reverb",
    "shifter",
)

#: EQ Eight exposes the same three continuous controls on each of its eight
#: bands. Names come from the captured Live 12 parameter list; the first
#: spelling is the one Live reports, the second is the older display form.
_EQ8_BANDS: tuple[int, ...] = (1, 2, 3, 4, 5, 6, 7, 8)


def _eq8_parameter_names() -> dict[str, tuple[str, ...]]:
    names: dict[str, tuple[str, ...]] = {
        "low_cut_freq": ("LowCut Frequency", "Low Cut Frequency", "1 Frequency A"),
        "high_cut_freq": ("HighCut Frequency", "High Cut Frequency", "8 Frequency A"),
        "output": ("Output",),
        "scale": ("Scale",),
        "adaptive_q": ("Adaptive Q",),
    }
    for band in _EQ8_BANDS:
        names[f"band{band}_freq"] = (f"{band} Frequency A", f"Band {band} Frequency")
        names[f"band{band}_gain"] = (f"{band} Gain A", f"Band {band} Gain")
        names[f"band{band}_q"] = (f"{band} Q A", f"{band} Resonance A", f"Band {band} Q")
    return names


_STANDARD_EFFECT_PARAMETER_NAMES: dict[str, dict[str, tuple[str, ...]]] = {
    "eq8": _eq8_parameter_names(),
    "limiter": {
        "gain": ("Gain", "Input Gain"),
        "ceiling": ("Ceiling",),
        "release": ("Release",),
        "lookahead": ("Lookahead", "Look Ahead"),
        "soft_clip": ("Soft Clip", "Softclip", "Maximize On"),
        "threshold": ("Threshold",),
        "output": ("Output",),
        "auto": ("Auto",),
        "link": ("Link",),
        "mode": ("Mode",),
    },
    "compressor": {
        "threshold": ("Threshold",),
        "ratio": ("Ratio",),
        "attack": ("Attack",),
        "release": ("Release",),
        "makeup": ("Makeup", "Make-up"),
        "knee": ("Knee",),
        "output": ("Output",),
        "dry_wet": ("Dry/Wet", "Dry Wet"),
        "lookahead": ("LookAhead", "Lookahead"),
        "model": ("Model",),
        "sc_gain": ("S/C Gain",),
        "sc_eq_freq": ("S/C EQ Freq",),
    },
    "auto_filter": {
        "frequency": ("Frequency",),
        "resonance": ("Resonance", "Reson"),
        "env_amount": ("Env Amount", "Envelope Amount"),
        "lfo_amount": ("LFO Amount",),
        "lfo_rate": ("LFO Rate",),
        "filter_type": ("Filter Type",),
        "filter_slope": ("Filter Slope",),
        "drive": ("Drive",),
        "output": ("Output",),
        "dry_wet": ("Dry/Wet", "Dry Wet"),
        "env_attack": ("Env Attack",),
        "env_release": ("Env Release",),
    },
    "reverb": {
        "decay_time": ("Decay Time",),
        "pre_delay": ("PreDelay", "Pre Delay", "Predelay"),
        "size": ("Size", "Room Size"),
        "input_filter_freq": ("Input Freq",),
        "input_filter_width": ("Input Width",),
        "diffusion": ("Diffusion",),
        "density": ("Density",),
        "stereo_image": ("Stereo Image",),
        "reflect_level": ("Reflect Level",),
        "diffuse_level": ("Diffuse Level",),
        "dry_wet": ("Dry/Wet", "Dry Wet"),
        "high_shelf_gain": ("HiShelf Gain",),
        "low_shelf_gain": ("LowShelf Gain",),
        "chorus_rate": ("Chorus Rate",),
        "chorus_amount": ("Chorus Amount",),
    },
    "utility": {
        "gain": ("Output",),
        "width": ("Width", "Stereo Width"),
        "balance": ("Balance",),
        "bass_mono": ("Bass Mono",),
        "bass_mono_frequency": ("Bass Mono Frequency", "Bass Freq"),
        "channel_mode": ("Channel Mode",),
        "mono": ("Mono",),
        "left_invert": ("Left Inv",),
        "right_invert": ("Right Inv",),
        "mute": ("Mute",),
        "dc_filter": ("DC Filter",),
    },
    "roar": {
        "drive": ("Drive",),
        "shaper1_type": ("Shaper 1 Type",),
        "shaper1_amount": ("Shaper 1 Amt",),
        "shaper1_bias": ("Shaper 1 Bias",),
        "filter1_freq": ("Flt 1 Freq",),
        "comp_amount": ("Comp Amt",),
        "tone_amount": ("Tone Amt",),
        "tone_freq": ("Tone Freq",),
        "feedback": ("Feedback",),
        "output": ("Output",),
        "dry_wet": ("Dry/Wet",),
    },
    "hybrid_reverb": {
        "send_gain": ("Send Gain",),
        "routing": ("Routing",),
        "blend": ("Blend",),
        "algo_type": ("Algo Type",),
        "decay": ("Decay",),
        "size": ("Size",),
        "damping": ("Damping",),
        "diffusion": ("Diffusion",),
        "modulation": ("Modulation",),
        "predelay": ("Predelay",),
        "width": ("Width",),
        "vintage": ("Vintage",),
        "freeze": ("Freeze",),
        "dry_wet": ("Dry/Wet",),
    },
    "shifter": {
        "mode": ("Mode",),
        "pitch_coarse": ("Pitch Coarse",),
        "pitch_fine": ("Pitch Fine",),
        "fshift_coarse": ("FShift Coarse",),
        "rm_coarse": ("RM Coarse",),
        "wide": ("Wide",),
        "tone": ("Tone",),
        "lfo_waveform": ("Lfo Waveform",),
        "lfo_rate_hz": ("Lfo Rate Hz",),
        "lfo_amount_st": ("Lfo Amount St",),
        "delay_time": ("Delay Time",),
        "delay_feedback": ("Delay Feedback",),
        "dry_wet": ("Dry/Wet",),
    },
}

_DETECTION_LABELS: dict[str, tuple[str, ...]] = {
    "eq8": ("eq eight", "eq8"),
    "limiter": ("limiter",),
    "compressor": ("compressor",),
    "auto_filter": ("auto filter", "autofilter"),
    "reverb": ("reverb",),
    "utility": ("utility",),
    "roar": ("roar",),
    "hybrid_reverb": ("hybrid reverb", "hybrid"),
    "shifter": ("shifter",),
}

# Devices whose labels contain a supported signature but whose parameters do not
# match that type's key catalog. Glue Compressor has no Makeup and uses raw dB and
# stepped values, so it must not be treated as Compressor even when renamed.
_DETECTION_EXCLUSIONS: dict[str, tuple[str, ...]] = {
    "compressor": ("glue compressor", "gluecompressor"),
    "reverb": ("hybrid reverb", "hybridreverb"),
    "shifter": ("frequency shifter", "frequencyshifter"),
}


def _normalize_label(value: str) -> str:
    return " ".join(value.strip().lower().split())


def canonicalize_effect_type(value: str) -> str:
    normalized = _normalize_label(value).replace("-", "_")
    if normalized not in _STANDARD_EFFECT_PARAMETER_NAMES:
        raise ValueError(f"unsupported effect_type: {value!r}")
    return normalized


def detect_effect_type(device: Any) -> str | None:
    # Users can rename a device, so its own name only counts when the class matches no type.
    class_labels = [
        _normalize_label(str(getattr(device, attr, "")))
        for attr in ("class_name", "class_display_name")
    ]
    name = _normalize_label(str(getattr(device, "name", "")))
    for labels in (class_labels, [name]):
        for effect_type in SUPPORTED_EFFECT_TYPES:
            if _is_excluded(effect_type, [*class_labels, *labels]):
                continue
            if _matches_signature(effect_type, labels):
                return effect_type
    return None


def _is_excluded(effect_type: str, labels: list[str]) -> bool:
    exclusions = _DETECTION_EXCLUSIONS.get(effect_type, ())
    return any(exclusion in label for label in labels for exclusion in exclusions)


def _matches_signature(effect_type: str, labels: list[str]) -> bool:
    signatures = _DETECTION_LABELS[effect_type]
    return any(signature in label for label in labels for signature in signatures)


def standard_parameter_alias_map(effect_type: str) -> dict[str, tuple[str, ...]]:
    parsed_type = canonicalize_effect_type(effect_type)
    return dict(_STANDARD_EFFECT_PARAMETER_NAMES[parsed_type])


def standard_effect_keys(effect_type: str) -> list[str]:
    return list(standard_parameter_alias_map(effect_type).keys())


def resolve_standard_effect_key_indexes(
    parameter_names: list[str], effect_type: str
) -> tuple[dict[str, int], list[str]]:
    expected_map = standard_parameter_alias_map(effect_type)
    normalized_to_index: dict[str, int] = {}
    for index, name in enumerate(parameter_names):
        normalized_name = _normalize_label(str(name))
        if normalized_name and normalized_name not in normalized_to_index:
            normalized_to_index[normalized_name] = index

    key_indexes: dict[str, int] = {}
    missing_keys: list[str] = []
    for key, aliases in expected_map.items():
        resolved_index: int | None = None
        for alias in aliases:
            candidate = normalized_to_index.get(_normalize_label(alias))
            if candidate is not None:
                resolved_index = candidate
                break
        if resolved_index is None:
            missing_keys.append(key)
            continue
        key_indexes[key] = resolved_index
    return key_indexes, missing_keys
