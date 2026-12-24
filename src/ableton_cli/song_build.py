"""Declarative song spec compiler producing idempotent batch steps."""

from __future__ import annotations

import json
import math
import random
import tomllib
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

from .harmony import HarmonyError, parse_progression, progression_notes
from .music_theory import root_pitch_class
from .pattern_notation import PatternSyntaxError, compile_pattern
from .pattern_notation import parse as parse_pattern


class SongBuildError(ValueError):
    """Raised when a declarative song spec is invalid."""


def load_song_spec(path: Path) -> dict[str, Any]:
    try:
        raw = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        raise SongBuildError(f"song spec could not be read: {path}") from exc
    try:
        payload = tomllib.loads(raw) if path.suffix.lower() == ".toml" else json.loads(raw)
    except (ValueError, tomllib.TOMLDecodeError) as exc:
        raise SongBuildError(f"invalid song spec {path}: {exc}") from exc
    if not isinstance(payload, dict):
        raise SongBuildError("song spec must decode to an object")
    return payload


def _number(value: Any, what: str) -> float:
    try:
        number = float(value)
    except (TypeError, ValueError, OverflowError) as exc:
        raise SongBuildError(f"{what} must be a number, got {value!r}") from exc
    if not math.isfinite(number):
        raise SongBuildError(f"{what} must be finite, got {value!r}")
    return number


def _clip_length(target_key: str, clip_spec: dict[str, Any]) -> float:
    length = _number(clip_spec.get("length", 4.0), f"clip {target_key!r} length")
    if length <= 0:
        raise SongBuildError(f"clip {target_key!r} length must be > 0, got {length}")
    return length


def _items(spec: dict[str, Any], name: str) -> list[Any]:
    value = spec.get(name) or []
    if not isinstance(value, list):
        raise SongBuildError(f"{name} must be an array, got {value!r}")
    return value


_NOTE_SOURCES = ("notes", "pattern", "progression")


def _clip_seed(target_key: str) -> int:
    """32-bit FNV-1a of the clip key, so chance patterns compile the same on every run."""
    value = 0x811C9DC5
    for byte in target_key.encode("utf-8"):
        value = ((value ^ byte) * 0x01000193) & 0xFFFFFFFF
    return value


def _compile_clip_notes(target_key: str, clip_spec: dict[str, Any]) -> list[dict[str, Any]]:
    if "notes" in clip_spec:
        if not isinstance(clip_spec["notes"], list):
            raise SongBuildError(f"clip {target_key!r} notes must be an array")
        # The remote requires mute on every note; the spec may leave it out like _notes_match does.
        return [
            {**note, "mute": bool(note.get("mute", False))} if isinstance(note, dict) else note
            for note in clip_spec["notes"]
        ]
    length = _clip_length(target_key, clip_spec)
    if "pattern" in clip_spec:
        try:
            node = parse_pattern(str(clip_spec["pattern"]))
            return compile_pattern(
                node,
                pattern_length=length,
                default_velocity=int(_number(clip_spec.get("velocity", 100), "velocity")),
                gate=_number(clip_spec.get("gate", 1.0), "gate"),
                cycles=int(_number(clip_spec.get("cycles", 1), "cycles")),
                rng=random.Random(_clip_seed(target_key)),
            )
        except (PatternSyntaxError, ValueError) as exc:
            raise SongBuildError(f"invalid clip pattern: {exc}") from exc
    if "progression" in clip_spec:
        try:
            chords = parse_progression(str(clip_spec["progression"]), key=clip_spec.get("key"))
            return progression_notes(
                chords,
                beats_per_chord=_number(clip_spec.get("bars_per_chord", 1.0), "bars_per_chord")
                * 4.0,
                voicing=str(clip_spec.get("voicing", "close")),
                rhythm=clip_spec.get("rhythm"),
            )
        except SongBuildError:
            raise
        except (HarmonyError, TypeError, ValueError, AttributeError) as exc:
            raise SongBuildError(f"invalid clip progression: {exc}") from exc
    return []


def _append_instrument_step(
    entry: dict[str, Any],
    *,
    idx: int,
    name: str,
    existing_devices: list[Any],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> None:
    instrument = entry.get("instrument")
    if not instrument or existing_devices:
        return
    target = str(instrument)
    uri, path = (target, None) if ":" in target else (None, target)
    steps.append(
        {
            "name": "load_instrument_or_effect",
            "args": {"track": idx, "uri": uri, "path": path, "target_track_mode": "existing"},
            "label": f"load instrument on {name}",
        }
    )
    changes.append({"kind": "instrument_load", "track": name, "target": target})


def _plan_single_track(
    entry: dict[str, Any],
    by_name: dict[str, dict[str, Any]],
    next_index: int,
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> tuple[str, int, int]:
    name = str(entry.get("name", "")).strip()
    if not name:
        raise SongBuildError("each track entry must have a non-empty name")
    kind = str(entry.get("type", "midi")).lower()
    if kind not in {"midi", "audio"}:
        raise SongBuildError(f"track {name!r} type must be midi or audio, got {kind!r}")
    if name in by_name:
        idx = int(by_name[name]["index"])
        existing_devices = by_name[name].get("devices") or []
    else:
        idx = next_index
        next_index += 1
        cmd = "create_midi_track" if kind == "midi" else "create_audio_track"
        steps.append({"name": cmd, "args": {"index": idx}, "label": f"create track {name}"})
        steps.append(
            {
                "name": "set_track_name",
                "args": {"track_ref": {"mode": "index", "index": idx}, "name": name},
                "label": f"name track {name}",
            }
        )
        changes.append({"kind": "track_create", "name": name, "type": kind, "index": idx})
        existing_devices = []
    _append_instrument_step(
        entry, idx=idx, name=name, existing_devices=existing_devices, steps=steps, changes=changes
    )
    return name, idx, next_index


def _plan_tracks(
    spec_tracks: list[dict[str, Any]],
    existing_tracks: list[dict[str, Any]],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> dict[str, int]:
    by_name = {str(tr["name"]): tr for tr in existing_tracks}
    track_indices: dict[str, int] = {str(tr["name"]): int(tr["index"]) for tr in existing_tracks}
    names = [str(tr["name"]) for tr in existing_tracks]
    duplicates = {name for name in names if names.count(name) > 1}
    next_index = len(existing_tracks)
    for entry in spec_tracks:
        if not isinstance(entry, dict):
            raise SongBuildError(f"each track entry must be an object, got {entry!r}")
        name = str(entry.get("name", "")).strip()
        if name in duplicates:
            raise SongBuildError(
                f"track {name!r} matches more than one existing track; rename the duplicates"
            )
        name, idx, next_index = _plan_single_track(entry, by_name, next_index, steps, changes)
        track_indices[name] = idx
    return track_indices


def _plan_single_scene(
    idx: int,
    raw_name: str,
    existing_scenes: list[dict[str, Any]],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> str:
    name = str(raw_name).strip()
    if not name:
        raise SongBuildError("scene names must not be empty")
    if idx >= len(existing_scenes):
        steps.append(
            {"name": "create_scene", "args": {"index": idx}, "label": f"create scene {name}"}
        )
        steps.append(
            {
                "name": "set_scene_name",
                "args": {"scene": idx, "name": name},
                "label": f"name scene {name}",
            }
        )
        changes.append({"kind": "scene_create", "name": name, "index": idx})
        return name
    if str(existing_scenes[idx].get("name", "")) != name:
        steps.append(
            {
                "name": "set_scene_name",
                "args": {"scene": idx, "name": name},
                "label": f"rename scene {idx}",
            }
        )
        changes.append({"kind": "scene_rename", "name": name, "index": idx})
    return name


def _plan_scenes(
    spec_scenes: list[str],
    existing_scenes: list[dict[str, Any]],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> dict[str, int]:
    scene_indices: dict[str, int] = {}
    for idx, raw_name in enumerate(spec_scenes):
        name = _plan_single_scene(idx, raw_name, existing_scenes, steps, changes)
        scene_indices[name] = idx
    return scene_indices


_NOTE_TOLERANCE = 1e-4
_NUMERIC_NOTE_FIELDS = (
    "start_time",
    "pitch",
    "duration",
    "velocity",
    "release_velocity",
    "probability",
    "velocity_deviation",
)


def _notes_match(compiled: Sequence[dict[str, Any]], existing: Sequence[dict[str, Any]]) -> bool:
    """Compare compiled notes with Live's read-back, ignoring note ids and float noise."""
    if len(compiled) != len(existing):
        return False
    left = sorted(compiled, key=lambda note: (float(note["start_time"]), int(note["pitch"])))
    right = sorted(existing, key=lambda note: (float(note["start_time"]), int(note["pitch"])))
    for expected, actual in zip(left, right, strict=True):
        if int(expected["pitch"]) != int(actual["pitch"]):
            return False
        if int(expected.get("velocity", 100)) != int(actual.get("velocity", 100)):
            return False
        if bool(expected.get("mute", False)) != bool(actual.get("mute", False)):
            return False
        if int(expected.get("release_velocity", 64)) != int(actual.get("release_velocity", 64)):
            return False
        for field, default in (
            ("start_time", 0.0),
            ("duration", 0.0),
            ("probability", 1.0),
            ("velocity_deviation", 0.0),
        ):
            if abs(float(expected.get(field, default)) - float(actual.get(field, default))) > (
                _NOTE_TOLERANCE
            ):
                return False
    return True


def _validate_notes_within_length(
    target_key: str, notes: Sequence[dict[str, Any]], length: float
) -> None:
    for index, note in enumerate(notes):
        where = f"clip {target_key!r} notes[{index}]"
        if not isinstance(note, dict):
            raise SongBuildError(f"{where} must be an object, got {note!r}")
        for field in ("start_time", "pitch", "duration"):
            if field not in note:
                raise SongBuildError(f"{where} missing {field}")
        for field in _NUMERIC_NOTE_FIELDS:
            if field in note:
                _number(note[field], f"{where} {field}")
        start = float(note["start_time"])
        if start < 0 or start >= length:
            raise SongBuildError(
                f"clip {target_key!r} has a note at beat {start} outside its length {length}"
            )


def _scale_matches(current: Any, target: dict[str, Any]) -> bool:
    if not isinstance(current, dict):
        return False
    if current.get("root_note") != target["root_note"]:
        return False
    for field in ("scale_name", "scale_mode"):
        if target[field] is not None and current.get(field) != target[field]:
            return False
    return True


def _plan_key(
    spec: dict[str, Any],
    scale_payload: dict[str, Any] | None,
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> None:
    key_spec = spec.get("key")
    if not isinstance(key_spec, dict):
        return
    root_raw = str(key_spec.get("root", "C"))
    try:
        root_num = root_pitch_class(root_raw)
    except ValueError as exc:
        raise SongBuildError(f"invalid song key root: {root_raw!r}") from exc
    target = {
        "root_note": root_num,
        "scale_name": key_spec.get("name"),
        "scale_mode": key_spec.get("mode"),
    }
    if _scale_matches(scale_payload, target):
        return
    steps.append(
        {
            "name": "song_scale_set",
            "args": target,
            "label": "set song scale",
        }
    )
    changes.append({"kind": "key", "key": key_spec})


def _plan_single_clip(
    target_key: str,
    clip_spec: dict[str, Any],
    track_indices: dict[str, int],
    scene_indices: dict[str, int],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
    *,
    occupied_clips: dict[int, frozenset[int]] | None,
    clip_notes_reader: Callable[[int, int], dict[str, Any] | None] | None,
) -> None:
    if "/" not in target_key:
        raise SongBuildError(f"clip target must be Track/Scene, got {target_key!r}")
    track_name, scene_name = target_key.split("/", 1)
    if track_name not in track_indices:
        raise SongBuildError(f"unknown track in clips: {track_name!r}")
    if scene_name not in scene_indices:
        raise SongBuildError(f"unknown scene in clips: {scene_name!r}")
    t_idx, s_idx = track_indices[track_name], scene_indices[scene_name]
    if not isinstance(clip_spec, dict):
        raise SongBuildError(f"clip {target_key!r} must be an object, got {clip_spec!r}")
    length = _clip_length(target_key, clip_spec)
    has_notes = any(source in clip_spec for source in _NOTE_SOURCES)
    notes = _compile_clip_notes(target_key, clip_spec)
    _validate_notes_within_length(target_key, notes, length)

    occupied = occupied_clips is not None and s_idx in occupied_clips.get(t_idx, frozenset())
    if occupied:
        if clip_notes_reader is None:
            raise SongBuildError(
                f"clip {target_key!r} already exists; pass clip notes to reconcile it"
            )
        existing = clip_notes_reader(t_idx, s_idx)
        if existing is None:
            raise SongBuildError(
                f"clip {target_key!r} is occupied by a non-MIDI clip; clear the slot first"
            )
        resize = abs(float(existing["length"]) - length) > _NOTE_TOLERANCE
        # Live plays only the loop, so notes written from beat 0 need the loop to start there.
        loop_moved = has_notes and abs(float(existing.get("loop_start") or 0.0)) > _NOTE_TOLERANCE
        rewrite = has_notes and (resize or not _notes_match(notes, existing["notes"]))
        if not (resize or loop_moved or rewrite):
            return
        if resize or loop_moved:
            steps.append(
                {
                    "name": "clip_loop_set",
                    "args": {
                        "track": t_idx,
                        "clip": s_idx,
                        "start": 0.0,
                        "end": length,
                        "enabled": True,
                    },
                    "label": f"resize clip {target_key}",
                }
            )
        if rewrite:
            steps.append(
                {
                    "name": "replace_clip_notes",
                    "args": {"track": t_idx, "clip": s_idx, "notes": notes},
                    "label": f"repopulate clip {target_key}",
                }
            )
        changes.append({"kind": "clip", "target": target_key, "note_count": len(notes)})
        return

    steps.append(
        {
            "name": "create_clip",
            "args": {"track": t_idx, "clip": s_idx, "length": length},
            "label": f"create clip {target_key}",
        }
    )
    if notes:
        steps.append(
            {
                "name": "replace_clip_notes",
                "args": {"track": t_idx, "clip": s_idx, "notes": notes},
                "label": f"populate clip {target_key}",
            }
        )
    changes.append({"kind": "clip", "target": target_key, "note_count": len(notes)})


def _plan_clips(
    clips_spec: dict[str, Any],
    track_indices: dict[str, int],
    scene_indices: dict[str, int],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
    *,
    occupied_clips: dict[int, frozenset[int]] | None,
    clip_notes_reader: Callable[[int, int], dict[str, Any] | None] | None,
) -> None:
    for target_key, clip_spec in clips_spec.items():
        _plan_single_clip(
            target_key,
            clip_spec,
            track_indices,
            scene_indices,
            steps,
            changes,
            occupied_clips=occupied_clips,
            clip_notes_reader=clip_notes_reader,
        )


def _plan_tempo(
    spec: dict[str, Any],
    song_info: dict[str, Any],
    steps: list[dict[str, Any]],
    changes: list[dict[str, Any]],
) -> None:
    raw = spec.get("tempo")
    if raw is None:
        return
    target_tempo = _number(raw, "tempo")
    if target_tempo <= 0:
        raise SongBuildError(f"tempo must be > 0, got {target_tempo}")
    current_tempo = float(song_info.get("tempo", 0.0))
    if abs(current_tempo - target_tempo) > 1e-6:
        steps.append({"name": "set_tempo", "args": {"tempo": target_tempo}, "label": "set tempo"})
        changes.append({"kind": "tempo", "from": current_tempo, "to": target_tempo})


def compile_song_build_plan(
    spec: dict[str, Any],
    *,
    song_info: dict[str, Any],
    tracks_payload: dict[str, Any],
    scenes_payload: dict[str, Any],
    scale_payload: dict[str, Any] | None = None,
    occupied_clips: dict[int, frozenset[int]] | None = None,
    clip_notes_reader: Callable[[int, int], dict[str, Any] | None] | None = None,
) -> dict[str, Any]:
    steps: list[dict[str, Any]] = []
    changes: list[dict[str, Any]] = []
    _plan_tempo(spec, song_info, steps, changes)
    _plan_key(spec, scale_payload, steps, changes)
    existing_tracks = list(tracks_payload.get("tracks") or [])
    existing_scenes = list(scenes_payload.get("scenes") or [])
    track_indices = _plan_tracks(_items(spec, "tracks"), existing_tracks, steps, changes)
    scene_indices = _plan_scenes(_items(spec, "scenes"), existing_scenes, steps, changes)
    scene_indices = {
        **{str(scene.get("name", "")): idx for idx, scene in enumerate(existing_scenes)},
        **scene_indices,
    }
    clips_spec = spec.get("clips") or {}
    if not isinstance(clips_spec, dict):
        raise SongBuildError("clips must be a mapping of Track/Scene -> clip spec")
    _plan_clips(
        clips_spec,
        track_indices,
        scene_indices,
        steps,
        changes,
        occupied_clips=occupied_clips,
        clip_notes_reader=clip_notes_reader,
    )
    return {
        "in_sync": len(steps) == 0,
        "step_count": len(steps),
        "changes": changes,
        "steps": steps,
    }
