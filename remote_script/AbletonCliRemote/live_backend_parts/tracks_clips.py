from __future__ import annotations

import math
import os
from collections.abc import Callable
from typing import Any

from ..command_backend import CommandError
from .base import _invalid_argument, _not_supported_by_live_api, _undo_step

_MAX_COLOR = 0xFFFFFF

# Settable audio clip props copied onto a re-created clip, in write order:
# warping sets the loop units, and loop points must land before the markers.
_REPLACE_PROPS_BEFORE_RANGES = (
    "name",
    "color",
    "color_index",
    "gain",
    "pitch_coarse",
    "pitch_fine",
    "warping",
    "warp_mode",
    "looping",
)
_REPLACE_RANGES = (("loop_start", "loop_end"), ("start_marker", "end_marker"))
_REPLACE_PROPS_AFTER_RANGES = ("launch_mode", "launch_quantization", "legato", "muted", "ram_mode")
_REPLACE_PROPS = (
    _REPLACE_PROPS_BEFORE_RANGES
    + tuple(attr for pair in _REPLACE_RANGES for attr in pair)
    + _REPLACE_PROPS_AFTER_RANGES
)


def require_audio_file(audio_path: str) -> None:
    if not os.path.isfile(audio_path):
        raise _invalid_argument(
            message=f"audio_path does not exist or is not a file: {audio_path}",
            hint="Pass an existing audio file path.",
        )


def create_replacement_audio_clip(recreate: Callable[[], Any], audio_path: str) -> Any:
    """Runs `recreate` after the old clip is gone; it returns the new clip or its index."""
    try:
        created = recreate()
        if created is None:
            raise RuntimeError("no clip was created")
    except Exception as exc:  # noqa: BLE001
        raise CommandError(
            code="INTERNAL_ERROR",
            message=f"Live could not create an audio clip from {audio_path}: {exc}",
            hint="The old clip was deleted in the same undo step; undo once in Live to restore it.",
        ) from exc
    return created


def clip_gain_db(clip_obj: Any) -> float | None:
    """The clip gain in dB as Live shows it; None when unknown or -inf."""
    # Live raises RuntimeError, not AttributeError, for gain on a MIDI clip.
    if getattr(clip_obj, "is_midi_clip", False):
        return None
    text = getattr(clip_obj, "gain_display_string", None)
    if isinstance(text, str):
        try:
            return float(text.replace("dB", "").strip())
        except ValueError:
            return None
    cached = getattr(clip_obj, "_ableton_cli_gain_db", None)
    return float(cached) if isinstance(cached, (int, float)) else None


def set_clip_gain_db(clip_obj: Any, db: float) -> float | None:
    """Sets the clip gain to `db`. Live's clip.gain is a 0..1 fader value with its own curve,
    so on Live the value is found by bisection against gain_display_string."""
    # Live's gain properties raise on a MIDI clip, and a None reading inside the
    # bisection would walk the fader to its maximum, so reject MIDI before any read.
    if getattr(clip_obj, "is_midi_clip", False):
        raise _invalid_argument(
            message="clip must be an audio clip",
            hint="Use an audio clip before setting clip gain.",
        )
    if not hasattr(clip_obj, "gain"):
        raise _not_supported_by_live_api(
            message="Clip gain API is not available in Live API",
            hint="Use a Live version exposing clip.gain.",
        )
    if not isinstance(getattr(clip_obj, "gain_display_string", None), str):
        # APIs without a display string take linear amplitude.
        clip_obj.gain = math.pow(10.0, float(db) / 20.0)
        clip_obj._ableton_cli_gain_db = float(db)  # noqa: SLF001
        return float(db)
    lo, hi = 0.0, 1.0
    for _ in range(40):
        mid = (lo + hi) / 2.0
        clip_obj.gain = mid
        shown = clip_gain_db(clip_obj)
        if shown is None or shown < db:
            lo = mid
        else:
            hi = mid
    clip_obj.gain = hi
    return clip_gain_db(clip_obj)


def _marker_times(marker: Any) -> tuple[float, float]:
    if isinstance(marker, dict):
        return float(marker.get("beat_time", 0.0)), float(marker.get("sample_time", 0.0))
    return float(marker.beat_time), float(marker.sample_time)


def interpolate_sample_time(markers: list[tuple[float, float]], beat_time: float) -> float | None:
    """Sample time (seconds) at `beat_time`, on the line between the nearest warp markers."""
    points = sorted(markers)
    if len(points) < 2:
        return None
    right = next((i for i, p in enumerate(points) if p[0] >= beat_time), len(points) - 1)
    i = min(max(right, 1), len(points) - 1)
    (b0, s0), (b1, s1) = points[i - 1], points[i]
    if b1 == b0:
        return s0
    return s0 + (beat_time - b0) * (s1 - s0) / (b1 - b0)


class LiveBackendTracksClipsMixin:
    _WARP_MODE_VALUES = {
        "beats": 0,
        "tones": 1,
        "texture": 2,
        "re-pitch": 3,
        "repitch": 3,
        "complex": 4,
        "rex": 5,
        "complex-pro": 6,
        "complex_pro": 6,
    }

    @staticmethod
    def _clip_groove_attr_name(clip_obj: Any) -> str | None:
        for attribute in ("groove", "groove_assignment"):
            if hasattr(clip_obj, attribute):
                return attribute
        return None

    @staticmethod
    def _clip_groove_amount_attr_name(clip_obj: Any) -> str | None:
        for attribute in ("groove_amount", "groove_amount_value"):
            if hasattr(clip_obj, attribute):
                return attribute
        return None

    def _require_clip_with_groove_support(self, *, track: int, clip: int) -> tuple[Any, str]:
        slot = self._ctx._clip_slot_at(track, clip)
        if not slot.has_clip:
            raise _invalid_argument(
                message="No clip in slot",
                hint="Create a clip in the target slot before using groove commands.",
            )
        clip_obj = slot.clip
        assert clip_obj is not None
        groove_attr = self._clip_groove_attr_name(clip_obj)
        if groove_attr is None:
            raise _not_supported_by_live_api(
                message="Clip groove API is not available in Live API",
                hint="Use a Live version exposing clip groove assignment.",
            )
        return clip_obj, groove_attr

    @staticmethod
    def _is_groove_item_name(name: str) -> bool:
        return name.lower().endswith(".agr")

    def _groove_in_pool(self, name: str) -> Any | None:
        pool = getattr(self._ctx._song(), "groove_pool", None)
        for groove in list(getattr(pool, "grooves", []) or []):
            if str(getattr(groove, "name", "")) == name:
                return groove
        return None

    @staticmethod
    def _looks_like_uri(target: str) -> bool:
        # Browser URIs such as query:LivePacks#www.ableton.com/0:Grooves:... contain "/" too;
        # a path never has ":" in its first segment.
        head = target.split("/", 1)[0]
        return ":" in head

    def _resolve_groove_target(self, target: str) -> dict[str, Any]:
        parsed_target = str(target).strip()
        if "/" in parsed_target and not self._looks_like_uri(parsed_target):
            item = self._ctx.services.browser._resolve_browser_path(parsed_target)
            item_path = parsed_target
            uri_raw = getattr(item, "uri", None)
            item_uri = str(uri_raw).strip() if uri_raw is not None else None
        elif ":" in parsed_target:
            item = self._ctx.services.browser._find_browser_item_by_uri(parsed_target)
            if item is None:
                raise _invalid_argument(
                    message=f"Browser item with URI '{parsed_target}' not found",
                    hint="Use browser search/items to choose a valid groove URI.",
                )
            item_path = self._ctx.services.browser._item_path_by_uri(parsed_target)
            uri_raw = getattr(item, "uri", None)
            item_uri = str(uri_raw).strip() if uri_raw is not None else parsed_target
        else:
            raise _invalid_argument(
                message=f"target must include '/' (path) or ':' (uri), got {parsed_target!r}",
                hint="Use a groove path from browser search, like "
                "packs/Core Library/Grooves/Swing/Basic/Swing 16ths 52.agr.",
            )

        item_name = str(getattr(item, "name", "")).strip()
        if not self._is_groove_item_name(item_name):
            raise _invalid_argument(
                message=f"Target is not a groove .agr item: {item_name or parsed_target}",
                hint="Select a .agr groove file from browser search/items.",
            )

        return {
            "uri": item_uri,
            "path": item_path,
            "name": item_name,
            "item": item,
        }

    def _clip_groove_payload(
        self,
        *,
        track: int,
        clip: int,
        clip_obj: Any,
        groove_attr: str,
    ) -> dict[str, Any]:
        current_groove = getattr(clip_obj, groove_attr, None)
        stored_uri = getattr(clip_obj, "_ableton_cli_groove_uri", None)
        stored_path = getattr(clip_obj, "_ableton_cli_groove_path", None)
        stored_name = getattr(clip_obj, "_ableton_cli_groove_name", None)
        groove_uri = (
            str(stored_uri).strip()
            if isinstance(stored_uri, str) and str(stored_uri).strip()
            else None
        )
        if groove_uri is None and isinstance(current_groove, str):
            normalized_current = current_groove.strip()
            groove_uri = normalized_current or None
        # On Live the clip holds a Groove object from the song's groove pool; its name is the
        # .agr file name without the extension.
        pool_name = None
        if current_groove is not None and not isinstance(current_groove, str):
            try:
                pool_name = str(getattr(current_groove, "name", "") or "").strip() or None
            except Exception:
                pool_name = None
        groove_path = (
            str(stored_path).strip()
            if isinstance(stored_path, str) and str(stored_path).strip()
            else None
        )
        groove_name = (
            str(stored_name).strip()
            if isinstance(stored_name, str) and str(stored_name).strip()
            else None
        )
        if pool_name is not None and (
            groove_name is None or groove_name.removesuffix(".agr") != pool_name
        ):
            # Changed outside ableton-cli (or never stored): trust the clip, not the cache.
            groove_uri, groove_path, groove_name = None, None, pool_name

        amount, _scope = self._groove_amount(clip_obj)

        return {
            "track": track,
            "clip": clip,
            "has_groove": bool(groove_uri or groove_path or groove_name),
            "groove_uri": groove_uri,
            "groove_path": groove_path,
            "groove_name": groove_name,
            "amount": amount,
        }

    def create_clip(self, track: int, clip: int, length: float) -> dict[str, Any]:
        slot = self._ctx._clip_slot_at(track, clip)
        if not getattr(self._ctx._track_at(track), "has_midi_input", True):
            raise _invalid_argument(
                message="MIDI clips can only be created on MIDI tracks",
                hint="Pick a MIDI track, or load audio with 'browser load'.",
            )
        if slot.has_clip:
            raise _invalid_argument(
                message="Clip slot already has a clip",
                hint="Use an empty clip slot.",
            )
        slot.create_clip(float(length))
        if not slot.has_clip:
            raise CommandError(
                code="INTERNAL_ERROR",
                message="Clip creation did not produce a clip",
                hint="Retry and check Ableton logs.",
            )
        clip_obj = slot.clip
        return {
            "track": track,
            "clip": clip,
            "name": str(getattr(clip_obj, "name", "")),
            "length": float(getattr(clip_obj, "length", length)),
        }

    def clip_groove_get(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj, groove_attr = self._require_clip_with_groove_support(track=track, clip=clip)
        return self._clip_groove_payload(
            track=track,
            clip=clip,
            clip_obj=clip_obj,
            groove_attr=groove_attr,
        )

    def _groove_amount(self, clip_obj: Any) -> tuple[float | None, str]:
        """The clip's own groove amount if Live exposes one, else the song-wide Global Amount."""
        amount_attr = self._clip_groove_amount_attr_name(clip_obj)
        if amount_attr is not None:
            raw = getattr(clip_obj, amount_attr, None)
            return (float(raw) if isinstance(raw, (int, float)) else None), "clip"
        raw = getattr(self._ctx._song(), "groove_amount", None)
        return (float(raw) if isinstance(raw, (int, float)) else None), "global"

    def clip_groove_set(self, track: int, clip: int, target: str) -> dict[str, Any]:
        clip_obj, groove_attr = self._require_clip_with_groove_support(track=track, clip=clip)
        target_info = self._resolve_groove_target(target)
        song = self._ctx._song()
        if getattr(song, "groove_pool", None) is None:
            # Older APIs take the browser reference directly.
            groove_value: Any = target_info["uri"] or target_info["path"]
        else:
            # Live 12 wants a Groove object: load the .agr into the pool once, then assign it.
            stem = str(target_info["name"]).removesuffix(".agr")
            groove_value = self._groove_in_pool(stem)
            if groove_value is None:
                self._ctx.services.browser._browser().load_item(target_info["item"])
                groove_value = self._groove_in_pool(stem)
            if groove_value is None:
                raise CommandError(
                    code="INTERNAL_ERROR",
                    message=f"Groove '{stem}' did not appear in the groove pool after loading",
                    hint="Open the Groove Pool in Live and drag the groove in once, then retry.",
                )
        setattr(clip_obj, groove_attr, groove_value)
        clip_obj._ableton_cli_groove_uri = target_info["uri"]  # noqa: SLF001
        clip_obj._ableton_cli_groove_path = target_info["path"]  # noqa: SLF001
        clip_obj._ableton_cli_groove_name = target_info["name"]  # noqa: SLF001
        return self._clip_groove_payload(
            track=track,
            clip=clip,
            clip_obj=clip_obj,
            groove_attr=groove_attr,
        )

    def clip_groove_amount_set(self, track: int, clip: int, value: float) -> dict[str, Any]:
        clip_obj, groove_attr = self._require_clip_with_groove_support(track=track, clip=clip)
        current_payload = self._clip_groove_payload(
            track=track,
            clip=clip,
            clip_obj=clip_obj,
            groove_attr=groove_attr,
        )
        if not current_payload["has_groove"]:
            raise _invalid_argument(
                message="No groove is assigned to this clip",
                hint="Set a groove with 'clip groove set' before changing amount.",
            )
        amount_attr = self._clip_groove_amount_attr_name(clip_obj)
        if amount_attr is not None:
            setattr(clip_obj, amount_attr, float(value))
            scope = "clip"
        else:
            # Live 12 has no per-clip amount; the Groove Pool's Global Amount scales every groove.
            self._ctx._song().groove_amount = float(value)
            scope = "global"
        payload = self._clip_groove_payload(
            track=track,
            clip=clip,
            clip_obj=clip_obj,
            groove_attr=groove_attr,
        )
        payload["amount_scope"] = scope
        return payload

    def clip_groove_clear(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj, groove_attr = self._require_clip_with_groove_support(track=track, clip=clip)
        try:
            setattr(clip_obj, groove_attr, None)
        except Exception as none_error:  # Live 12.4's binding accepts only a Groove object
            try:
                delattr(clip_obj, groove_attr)
            except Exception as del_error:
                raise _not_supported_by_live_api(
                    message=(
                        "Live does not let the API remove a clip's groove "
                        f"(set None: {none_error}; del: {del_error})"
                    ),
                    hint="Remove it in Live's clip view (Groove: None), or set a different groove.",
                ) from del_error
        clip_obj._ableton_cli_groove_uri = None  # noqa: SLF001
        clip_obj._ableton_cli_groove_path = None  # noqa: SLF001
        clip_obj._ableton_cli_groove_name = None  # noqa: SLF001
        return self._clip_groove_payload(
            track=track,
            clip=clip,
            clip_obj=clip_obj,
            groove_attr=groove_attr,
        )

    def set_clip_name(self, track: int, clip: int, name: str) -> dict[str, Any]:
        slot = self._ctx._clip_slot_at(track, clip)
        if not slot.has_clip:
            raise _invalid_argument(
                message="No clip in slot",
                hint="Create a clip in the target slot before renaming.",
            )
        clip_obj = slot.clip
        clip_obj.name = name
        return {"track": track, "clip": clip, "name": str(clip_obj.name)}

    def fire_clip(self, track: int, clip: int) -> dict[str, Any]:
        # Firing an empty slot is valid Live API usage: on an armed,
        # record-enabled track this is how session recording starts, so no
        # has_clip guard here (unlike the other clip-slot commands below,
        # which operate on an existing clip's contents).
        slot = self._ctx._clip_slot_at(track, clip)
        slot.fire()
        return {"track": track, "clip": clip, "fired": True}

    def stop_clip(self, track: int, clip: int) -> dict[str, Any]:
        slot = self._ctx._clip_slot_at(track, clip)
        if not slot.has_clip:
            raise _invalid_argument(
                message="No clip in slot",
                hint="Create a clip in the target slot before stopping.",
            )
        slot.stop()
        return {"track": track, "clip": clip, "stopped": True}

    def clip_active_get(self, track: int, clip: int) -> dict[str, Any]:
        slot = self._ctx._clip_slot_at(track, clip)
        if not slot.has_clip:
            raise _invalid_argument(
                message="No clip in slot",
                hint="Create a clip in the target slot before reading active state.",
            )
        clip_obj = slot.clip
        assert clip_obj is not None
        if not hasattr(clip_obj, "muted"):
            raise _not_supported_by_live_api(
                message="Clip active API is not available in Live API",
                hint="Use Ableton Live version exposing clip muted state.",
            )
        return {
            "track": track,
            "clip": clip,
            "active": not bool(clip_obj.muted),
        }

    def clip_active_set(self, track: int, clip: int, value: bool) -> dict[str, Any]:
        slot = self._ctx._clip_slot_at(track, clip)
        if not slot.has_clip:
            raise _invalid_argument(
                message="No clip in slot",
                hint="Create a clip in the target slot before updating active state.",
            )
        clip_obj = slot.clip
        assert clip_obj is not None
        if not hasattr(clip_obj, "muted"):
            raise _not_supported_by_live_api(
                message="Clip active API is not available in Live API",
                hint="Use Ableton Live version exposing clip muted state.",
            )
        clip_obj.muted = not bool(value)
        return {
            "track": track,
            "clip": clip,
            "active": not bool(clip_obj.muted),
        }

    def clip_color_get(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj = self._require_session_clip(track, clip, action="reading color")
        color = getattr(clip_obj, "color", None)
        if color is None:
            raise _not_supported_by_live_api(
                message="Clip color API is not available in Live API",
                hint="Use a Live version that exposes clip color to scripts.",
            )
        return {"track": track, "clip": clip, "color": int(color)}

    def clip_color_set(self, track: int, clip: int, color: int) -> dict[str, Any]:
        if color < 0 or color > _MAX_COLOR:
            raise _invalid_argument(
                message=f"color must be between 0 and {_MAX_COLOR}",
                hint="Pass a 24-bit RGB value such as 16711680 for red.",
            )
        clip_obj = self._require_session_clip(track, clip, action="updating color")
        if getattr(clip_obj, "color", None) is None:
            raise _not_supported_by_live_api(
                message="Clip color API is not available in Live API",
                hint="Use a Live version that exposes clip color to scripts.",
            )
        clip_obj.color = int(color)
        return {"track": track, "clip": clip, "color": int(clip_obj.color)}

    def clip_delete(self, track: int, clip: int) -> dict[str, Any]:
        self._require_session_clip(track, clip, action="deleting it")
        self._ctx._clip_slot_at(track, clip).delete_clip()
        return {"track": track, "clip": clip, "deleted": True}

    def _require_session_clip(self, track: int, clip: int, *, action: str) -> Any:
        slot = self._ctx._clip_slot_at(track, clip)
        if not slot.has_clip:
            raise _invalid_argument(
                message="No clip in slot",
                hint=f"Create a clip in the target slot before {action}.",
            )
        clip_obj = slot.clip
        assert clip_obj is not None
        return clip_obj

    def _require_session_audio_clip(self, track: int, clip: int, *, action: str) -> Any:
        clip_obj = self._require_session_clip(track, clip, action=action)
        if not bool(getattr(clip_obj, "is_audio_clip", False)):
            raise _invalid_argument(
                message="clip must be an audio clip",
                hint=f"Use an audio clip before {action}.",
            )
        return clip_obj

    def _clip_props_payload(
        self,
        *,
        clip_obj: Any,
        track: int,
        clip: int | None,
        index: int | None,
    ) -> dict[str, Any]:
        payload: dict[str, Any] = {
            "track": track,
            "name": str(self._safe_clip_attr(clip_obj, "name", "")),
            "length": self._ctx._safe_float(self._safe_clip_attr(clip_obj, "length")),
            "is_audio_clip": bool(self._safe_clip_attr(clip_obj, "is_audio_clip", False)),
            "is_midi_clip": bool(self._safe_clip_attr(clip_obj, "is_midi_clip", False)),
            "loop_start": self._ctx._safe_float(self._safe_clip_attr(clip_obj, "loop_start")),
            "loop_end": self._ctx._safe_float(self._safe_clip_attr(clip_obj, "loop_end")),
            "looping": bool(self._safe_clip_attr(clip_obj, "looping", False)),
            "start_marker": self._ctx._safe_float(self._safe_clip_attr(clip_obj, "start_marker")),
            "end_marker": self._ctx._safe_float(self._safe_clip_attr(clip_obj, "end_marker")),
            "warping": bool(self._safe_clip_attr(clip_obj, "warping", False)),
            "warp_mode": self._safe_clip_attr(clip_obj, "warp_mode"),
            "gain_db": clip_gain_db(clip_obj),
            "pitch_coarse": self._safe_clip_attr(clip_obj, "pitch_coarse"),
        }
        if clip is not None:
            payload["clip"] = clip
        if index is not None:
            payload["index"] = index
            payload["start_time"] = self._ctx._safe_float(
                self._safe_clip_attr(clip_obj, "start_time")
            )
        return payload

    @staticmethod
    def _set_required_clip_attr(clip_obj: Any, attr: str, value: Any, *, api_name: str) -> None:
        if not hasattr(clip_obj, attr):
            raise _not_supported_by_live_api(
                message=f"Clip {api_name} API is not available in Live API",
                hint=f"Use a Live version exposing clip.{attr}.",
            )
        setattr(clip_obj, attr, value)

    @classmethod
    def _set_required_clip_range(
        cls,
        clip_obj: Any,
        *,
        start_attr: str,
        end_attr: str,
        start: float,
        end: float,
        api_names: tuple[str, str],
    ) -> None:
        # Live rejects any single write that leaves start >= end, so moving a range
        # forward past the current end must write the end first.
        current_end = cls._safe_clip_attr(clip_obj, end_attr)
        writes = [(start_attr, start, api_names[0]), (end_attr, end, api_names[1])]
        if current_end is not None and start >= float(current_end):
            writes.reverse()
        for attr, value, write_api_name in writes:
            cls._set_required_clip_attr(clip_obj, attr, float(value), api_name=write_api_name)
        cls._verify_clip_range_applied(clip_obj, ((start_attr, start), (end_attr, end)))

    @classmethod
    def _verify_clip_range_applied(
        cls, clip_obj: Any, requested: tuple[tuple[str, float], ...]
    ) -> None:
        # Some writes are accepted without raising but ignored or clamped by Live
        # (e.g. start_marker past loop_end), so read every value back.
        mismatches = []
        for attr, value in requested:
            actual = cls._safe_clip_attr(clip_obj, attr)
            if actual is None or not math.isclose(float(actual), float(value), abs_tol=1e-6):
                mismatches.append({"attribute": attr, "requested": float(value), "actual": actual})
        if not mismatches:
            return
        summary = ", ".join(
            f"{item['attribute']} requested {item['requested']} but is {item['actual']}"
            for item in mismatches
        )
        hint = "Read clip props for the accepted values; the clip may be partially updated."
        if any(item["attribute"] == "start_marker" for item in mismatches):
            hint = (
                "Live ignores a start_marker past loop_end: set the loop range first, "
                "then the markers. The clip may be partially updated."
            )
        raise CommandError(
            code="INVALID_ARGUMENT",
            message=f"Live did not apply the requested clip range: {summary}",
            hint=hint,
            details={"mismatches": mismatches},
        )

    @staticmethod
    def _safe_clip_attr(clip_obj: Any, attr: str, default: Any = None) -> Any:
        try:
            return getattr(clip_obj, attr)
        except Exception:  # noqa: BLE001
            return default

    @classmethod
    def _warp_mode_value(cls, mode: str | int) -> int:
        if isinstance(mode, int):
            return mode
        normalized = str(mode).strip().lower()
        if normalized.isdecimal():
            return int(normalized)
        value = cls._WARP_MODE_VALUES.get(normalized)
        if value is None:
            raise _invalid_argument(
                message=f"unsupported warp mode: {mode}",
                hint="Use beats, tones, texture, re-pitch, complex, rex, or complex-pro.",
            )
        return value

    def clip_props_get(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj = self._require_session_clip(track, clip, action="reading clip properties")
        return self._clip_props_payload(clip_obj=clip_obj, track=track, clip=clip, index=None)

    def clip_file_path_get(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="reading clip file path")
        if not hasattr(clip_obj, "file_path"):
            raise _not_supported_by_live_api(
                message="Clip file_path API is not available in Live API",
                hint="Use a Live version exposing clip.file_path.",
            )
        file_path = self._safe_clip_attr(clip_obj, "file_path")
        if not file_path:
            raise _invalid_argument(
                message="Clip has no recorded/rendered file path",
                hint="Record or render audio into this clip before reading its file path.",
            )
        return {"track": track, "clip": clip, "file_path": str(file_path)}

    def clip_loop_set(
        self,
        track: int,
        clip: int,
        start: float,
        end: float,
        enabled: bool,
    ) -> dict[str, Any]:
        clip_obj = self._require_session_clip(track, clip, action="updating clip loop")
        self._set_required_clip_range(
            clip_obj,
            start_attr="loop_start",
            end_attr="loop_end",
            start=start,
            end=end,
            api_names=("loop start", "loop end"),
        )
        self._set_required_clip_attr(clip_obj, "looping", bool(enabled), api_name="loop")
        return self.clip_props_get(track, clip)

    def clip_marker_set(
        self,
        track: int,
        clip: int,
        start_marker: float,
        end_marker: float,
    ) -> dict[str, Any]:
        clip_obj = self._require_session_clip(track, clip, action="updating clip markers")
        self._set_required_clip_range(
            clip_obj,
            start_attr="start_marker",
            end_attr="end_marker",
            start=start_marker,
            end=end_marker,
            api_names=("start marker", "end marker"),
        )
        return self.clip_props_get(track, clip)

    def clip_warp_get(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="reading warp state")
        return {
            "track": track,
            "clip": clip,
            "warping": bool(getattr(clip_obj, "warping", False)),
            "warp_mode": getattr(clip_obj, "warp_mode", None),
            "available_warp_modes": list(getattr(clip_obj, "available_warp_modes", [])),
        }

    def clip_warp_set(
        self,
        track: int,
        clip: int,
        enabled: bool,
        mode: str | None,
    ) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="updating warp state")
        self._set_required_clip_attr(clip_obj, "warping", bool(enabled), api_name="warp")
        if mode is not None:
            self._set_required_clip_attr(
                clip_obj,
                "warp_mode",
                self._warp_mode_value(mode),
                api_name="warp mode",
            )
        return self.clip_warp_get(track, clip)

    def clip_warp_marker_list(self, track: int, clip: int) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="reading warp markers")
        markers = getattr(clip_obj, "warp_markers", None)
        if markers is None:
            raise _not_supported_by_live_api(
                message="Clip warp marker list API is not available in Live API",
                hint="Use a Live version exposing clip.warp_markers.",
            )
        return {
            "track": track,
            "clip": clip,
            "warp_markers": [
                {"beat_time": b, "sample_time": st} for b, st in (_marker_times(m) for m in markers)
            ],
        }

    def clip_warp_marker_add(
        self,
        track: int,
        clip: int,
        beat_time: float,
        sample_time: float | None,
    ) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="adding a warp marker")
        add_warp_marker = getattr(clip_obj, "add_warp_marker", None)
        if not callable(add_warp_marker):
            raise _not_supported_by_live_api(
                message="Clip warp marker write API is not available in Live API",
                hint="Use a Live version exposing clip.add_warp_marker.",
            )
        try:
            import Live  # noqa: PLC0415 - only exists inside Ableton Live

            marker_class = Live.Clip.WarpMarker
        except Exception:  # noqa: BLE001
            marker_class = None
        if marker_class is None:
            # Older APIs and test doubles take a dict.
            marker: Any = {"beat_time": float(beat_time)}
            if sample_time is not None:
                marker["sample_time"] = float(sample_time)
            add_warp_marker(marker)
        else:
            sample_time = self._add_live_warp_marker(
                clip_obj, marker_class, float(beat_time), sample_time
            )
        return {
            "track": track,
            "clip": clip,
            "beat_time": float(beat_time),
            "sample_time": float(sample_time) if sample_time is not None else None,
            "created": True,
        }

    @staticmethod
    def _add_live_warp_marker(
        clip_obj: Any, marker_class: Any, beat_time: float, sample_time: float | None
    ) -> float:
        """Live 12 wants a WarpMarker object. Its constructor's argument order is not documented,
        so each candidate is checked against clip.warp_markers and a misplaced marker is removed."""
        before = [_marker_times(m) for m in clip_obj.warp_markers]
        if sample_time is None:
            sample_time = interpolate_sample_time(before, beat_time)
            if sample_time is None:
                raise _invalid_argument(
                    message="sample_time is required when the clip has fewer than two warp markers",
                    hint="Pass sample_time in seconds.",
                )
        candidates = (
            lambda: marker_class(beat_time=beat_time, sample_time=sample_time),
            lambda: marker_class(sample_time, beat_time),
            lambda: marker_class(beat_time, sample_time),
        )
        errors = []
        for make in candidates:
            try:
                clip_obj.add_warp_marker(make())
            except Exception as error:  # noqa: BLE001
                errors.append(str(error))
                continue
            after = [_marker_times(m) for m in clip_obj.warp_markers]
            if any(abs(b - beat_time) < 1e-6 for b, _ in after):
                return float(sample_time)
            for b, _ in after:
                if all(abs(b - old) > 1e-6 for old, _ in before):
                    clip_obj.remove_warp_marker(b)
        raise CommandError(
            code="INTERNAL_ERROR",
            message=f"Live did not accept a warp marker at beat {beat_time}: {errors}",
            hint="Check that beat_time lies inside the clip.",
        )

    def clip_warp_marker_move(
        self,
        track: int,
        clip: int,
        beat_time: float,
        distance: float,
    ) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="moving a warp marker")
        move_warp_marker = getattr(clip_obj, "move_warp_marker", None)
        if not callable(move_warp_marker):
            raise _not_supported_by_live_api(
                message="Clip warp marker move API is not available in Live API",
                hint="Use a Live version exposing clip.move_warp_marker.",
            )
        move_warp_marker(float(beat_time), float(distance))
        return {
            "track": track,
            "clip": clip,
            "beat_time": float(beat_time),
            "distance": float(distance),
            "moved": True,
        }

    def clip_warp_marker_remove(
        self,
        track: int,
        clip: int,
        beat_time: float,
    ) -> dict[str, Any]:
        clip_obj = self._require_session_audio_clip(track, clip, action="removing a warp marker")
        remove_warp_marker = getattr(clip_obj, "remove_warp_marker", None)
        if not callable(remove_warp_marker):
            raise _not_supported_by_live_api(
                message="Clip warp marker remove API is not available in Live API",
                hint="Use a Live version exposing clip.remove_warp_marker.",
            )
        remove_warp_marker(float(beat_time))
        return {
            "track": track,
            "clip": clip,
            "beat_time": float(beat_time),
            "removed": True,
        }

    def clip_gain_set(self, track: int, clip: int, db: float) -> dict[str, Any]:
        clip_obj = self._require_session_clip(track, clip, action="updating clip gain")
        shown = set_clip_gain_db(clip_obj, float(db))
        return {"track": track, "clip": clip, "gain_db": shown, "gain": float(clip_obj.gain)}

    def clip_transpose_set(self, track: int, clip: int, semitones: int) -> dict[str, Any]:
        clip_obj = self._require_session_clip(track, clip, action="updating clip transpose")
        self._set_required_clip_attr(clip_obj, "pitch_coarse", int(semitones), api_name="transpose")
        return {"track": track, "clip": clip, "pitch_coarse": int(clip_obj.pitch_coarse)}

    def clip_file_replace(self, track: int, clip: int, audio_path: str) -> dict[str, Any]:
        # Live 12 has no Clip.replace_file: delete, re-create from the file, restore props.
        clip_obj = self._require_session_audio_clip(track, clip, action="replacing clip audio file")
        require_audio_file(audio_path)
        slot = self._ctx._clip_slot_at(track, clip)
        create_audio_clip = getattr(slot, "create_audio_clip", None)
        if not callable(create_audio_clip):
            raise _not_supported_by_live_api(
                message="Clip slot audio clip creation API is not available in Live API",
                hint="Use a Live version exposing ClipSlot.create_audio_clip (Live 12+).",
            )
        snapshot, lost = self._audio_clip_snapshot(clip_obj)

        def recreate() -> Any:
            create_audio_clip(audio_path)
            return slot.clip if slot.has_clip else None

        with _undo_step(self._ctx._song()):
            slot.delete_clip()
            new_clip = create_replacement_audio_clip(recreate, audio_path)
            restored, not_restored = self._restore_audio_clip_props(new_clip, snapshot)
        return {
            "track": track,
            "clip": clip,
            "audio_path": audio_path,
            "replaced": True,
            "restored": restored,
            "not_restored": not_restored,
            "lost": lost,
        }

    def _audio_clip_snapshot(self, clip_obj: Any) -> tuple[dict[str, Any], list[str]]:
        snapshot = {}
        for attr in _REPLACE_PROPS:
            value = self._safe_clip_attr(clip_obj, attr)
            if value is not None:
                snapshot[attr] = value
        lost = []
        if bool(self._safe_clip_attr(clip_obj, "has_envelopes", False)):
            lost.append("envelopes")
        if bool(snapshot.get("warping", False)):
            lost.append("warp_markers")
        return snapshot, lost

    def _restore_audio_clip_props(
        self, clip_obj: Any, snapshot: dict[str, Any]
    ) -> tuple[list[str], list[str]]:
        restored: list[str] = []
        not_restored: list[str] = []

        def write(attr: str) -> None:
            if attr not in snapshot:
                return
            try:
                setattr(clip_obj, attr, snapshot[attr])
            except Exception:  # noqa: BLE001
                not_restored.append(attr)
                return
            # Live accepts some writes without raising but ignores or clamps them.
            applied = self._clip_attr_matches(clip_obj, attr, snapshot[attr])
            (restored if applied else not_restored).append(attr)

        for attr in _REPLACE_PROPS_BEFORE_RANGES:
            write(attr)
        for start_attr, end_attr in _REPLACE_RANGES:
            # Live rejects a write that leaves start >= end, so a range past the
            # current end needs its end written first.
            current_end = self._safe_clip_attr(clip_obj, end_attr)
            start = snapshot.get(start_attr)
            end_first = start is not None and current_end is not None and start >= current_end
            for attr in (end_attr, start_attr) if end_first else (start_attr, end_attr):
                write(attr)
        for attr in _REPLACE_PROPS_AFTER_RANGES:
            write(attr)
        return restored, not_restored

    @classmethod
    def _clip_attr_matches(cls, clip_obj: Any, attr: str, expected: Any) -> bool:
        actual = cls._safe_clip_attr(clip_obj, attr)
        if isinstance(expected, float) and isinstance(actual, (int, float)):
            return math.isclose(float(actual), expected, abs_tol=1e-6)
        return actual == expected

    def _duplicate_clip_to_destination(
        self,
        *,
        track: int,
        destination_clip: int,
        source_clip: Any,
        source_length: float,
        live_notes: list[tuple[int, float, float, int, bool]],
    ) -> None:
        destination_slot = self._ctx._clip_slot_at(track, destination_clip)
        if destination_slot.has_clip:
            raise _invalid_argument(
                message=f"Destination clip slot already has a clip: {destination_clip}",
                hint="Use empty destination clip slots.",
            )

        destination_slot.create_clip(source_length)
        if not destination_slot.has_clip:
            raise CommandError(
                code="INTERNAL_ERROR",
                message="Clip duplication did not create destination clip",
                hint="Retry and check Ableton logs.",
            )
        destination_clip_obj = destination_slot.clip
        assert destination_clip_obj is not None
        if live_notes:
            destination_clip_obj.set_notes(tuple(live_notes))
        destination_clip_obj.name = str(getattr(source_clip, "name", ""))

    def _duplicate_audio_clip(self, track: int, source_slot: Any, destination: int) -> None:
        destination_slot = self._ctx._clip_slot_at(track, destination)
        if destination_slot.has_clip:
            raise _invalid_argument(
                message=f"Destination clip slot already has a clip: {destination}",
                hint="Use empty destination clip slots.",
            )
        duplicate_to = getattr(source_slot, "duplicate_clip_to", None)
        if not callable(duplicate_to):
            raise _not_supported_by_live_api(
                message="Audio clip duplication needs ClipSlot.duplicate_clip_to",
                hint="Use a Live version exposing ClipSlot.duplicate_clip_to.",
            )
        duplicate_to(destination_slot)

    def clip_duplicate(
        self,
        track: int,
        src_clip: int,
        dst_clip: int | None = None,
        dst_clips: list[int] | None = None,
    ) -> dict[str, Any]:
        if dst_clip is None and dst_clips is None:
            raise _invalid_argument(
                message="Either dst_clip or dst_clips must be provided",
                hint="Provide one destination clip slot or multiple destination clip slots.",
            )
        if dst_clip is not None and dst_clips is not None:
            raise _invalid_argument(
                message="dst_clip and dst_clips are mutually exclusive",
                hint="Provide either dst_clip or dst_clips.",
            )

        source_slot = self._ctx._clip_slot_at(track, src_clip)
        if not source_slot.has_clip:
            raise _invalid_argument(
                message="Source clip does not exist",
                hint="Create a clip in the source slot before duplicating.",
            )

        source_clip = source_slot.clip
        assert source_clip is not None
        source_length = float(getattr(source_clip, "length", 0.0))
        if source_length <= 0:
            raise _invalid_argument(
                message="Source clip length must be > 0",
                hint="Duplicate only clips with positive length.",
            )

        # Audio clips have no notes to rebuild a copy from; Live copies them slot to slot.
        is_audio = bool(getattr(source_clip, "is_audio_clip", False))
        source_notes = (
            [] if is_audio else self._ctx.services.clip_notes._clip_notes_extended(source_clip)
        )
        live_notes = [
            (
                int(note["pitch"]),
                float(note["start_time"]),
                float(note["duration"]),
                int(note["velocity"]),
                bool(note["mute"]),
            )
            for note in source_notes
        ]
        destination_clips = [dst_clip] if dst_clip is not None else list(dst_clips or [])
        if not destination_clips:
            raise _invalid_argument(
                message="dst_clips must not be empty",
                hint="Pass at least one destination clip index.",
            )
        seen: set[int] = set()
        for destination in destination_clips:
            if destination == src_clip:
                raise _invalid_argument(
                    message=f"Destination clip index must differ from src_clip ({src_clip})",
                    hint="Use destination clip slots that are not the source clip.",
                )
            if destination in seen:
                raise _invalid_argument(
                    message=f"Duplicate destination clip index: {destination}",
                    hint="Remove duplicate destination clip indexes.",
                )
            seen.add(destination)
            if is_audio:
                self._duplicate_audio_clip(track, source_slot, destination)
                continue
            self._duplicate_clip_to_destination(
                track=track,
                destination_clip=destination,
                source_clip=source_clip,
                source_length=source_length,
                live_notes=live_notes,
            )

        if len(destination_clips) == 1:
            return {
                "track": track,
                "src_clip": src_clip,
                "dst_clip": destination_clips[0],
                "duplicated": True,
                "note_count": len(live_notes),
            }
        return {
            "track": track,
            "src_clip": src_clip,
            "dst_clips": destination_clips,
            "duplicated": True,
            "duplicated_count": len(destination_clips),
            "note_count": len(live_notes),
        }
