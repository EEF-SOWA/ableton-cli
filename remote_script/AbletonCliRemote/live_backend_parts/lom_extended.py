"""Live Object Model reach beyond the original commands: whitelisted properties through
``lom_get``/``lom_set``, whitelisted methods through ``lom_call``, plus the LOM methods
(duplicate, crop, chains, variations, selection, views, recording) as commands of their own.

Property names and enum names come from ``dir()`` of Live 12.4.6's API classes and from the
docstrings registered in the Live binary (see docs/live-api-coverage.md). Live has no API for
group creation, track moves, follow actions or chain deletion.
"""

from __future__ import annotations

import functools
from typing import Any

from ..live_api import create_envelope_event
from .base import MAIN_TRACK_LOCATOR, _invalid_argument, _not_supported_by_live_api
from .lom_tables import _MAX_COLOR, KIND_TABLES, METHODS, PROPS, Method, Prop

#: Application.View names for view_show.
_VIEWS = {
    "session": ("focus", "Session"),
    "arranger": ("focus", "Arranger"),
    "browser": ("show", "Browser"),
    "detail": ("show", "Detail"),
    "detail_clip": ("show", "Detail/Clip"),
    "detail_device": ("show", "Detail/DeviceChain"),
}

_RECORD_FLAGS = ("session_record", "arrangement_overdub", "punch_in", "punch_out")


def _live_attr(path: str) -> Any:
    """Live.<path>, e.g. "Clip.LaunchMode"; None outside Live or when this Live lacks it."""
    try:
        import Live  # type: ignore[import-not-found]
    except ImportError:
        return None
    found: Any = Live
    for part in path.split("."):
        found = getattr(found, part, None)
    return found


def _enum_values(prop: Prop) -> dict[str, int]:
    """Name -> Live value. Read from Live's enum class when running inside Live."""
    enum_class = _live_attr(prop.enum) if prop.enum else None
    if enum_class is None or not all(hasattr(enum_class, name) for name in prop.names):
        return {name: index for index, name in enumerate(prop.names)}
    return {name: int(getattr(enum_class, name)) for name in prop.names}


def _check_number(name: str, prop: Prop, value: Any) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise _invalid_argument(message=f"{name} must be a number", hint="Pass a number.")
    if (prop.low is not None and value < prop.low) or (prop.high is not None and value > prop.high):
        raise _invalid_argument(
            message=f"{name} must be within {prop.low}..{prop.high}, got {value}",
            hint="Pass a value inside the range.",
        )
    return float(value)


def _scalar_to_live(name: str, prop: Prop, value: Any) -> Any:
    if prop.kind == "bool":
        if not isinstance(value, bool):
            raise _invalid_argument(message=f"{name} must be true or false", hint="Pass a bool.")
        return value
    if prop.kind == "str":
        if not isinstance(value, str):
            raise _invalid_argument(message=f"{name} must be a string", hint="Pass text.")
        return value
    if prop.kind == "rgb":
        if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= _MAX_COLOR:
            raise _invalid_argument(
                message=f"{name} must be a 24-bit RGB integer",
                hint="Pass a value such as 16711680 for red.",
            )
        return value
    if prop.kind == "enum":
        values = _enum_values(prop)
        if value not in values:
            raise _invalid_argument(
                message=f"{name} must be one of {', '.join(prop.names)}",
                hint="Pass one of the listed names.",
            )
        return values[value]
    number = _check_number(name, prop, value)
    if prop.kind == "int":
        if number != int(number):
            raise _invalid_argument(message=f"{name} must be a whole number", hint="Pass an int.")
        return int(number)
    return number


#: Object arguments given as a list of indexes; _lom_argument resolves them to Live objects.
_INDEX_LISTS = {
    "clip_slot": ("track", "slot"),
    "device_parameter": ("track", "device", "parameter"),
}
#: Object arguments given as one scalar: a parameter index on the device, or a browser URI or path.
_SCALAR_ARGUMENTS = {"parameter": Prop("int", 0, None), "browser_item": Prop("str")}


def _to_live(name: str, prop: Prop, value: Any) -> Any:
    """Validate a JSON value for a Live property or method argument and convert it."""
    if prop.kind in _SCALAR_ARGUMENTS:
        return _scalar_to_live(name, _SCALAR_ARGUMENTS[prop.kind], value)
    if prop.kind in _INDEX_LISTS:
        fields = _INDEX_LISTS[prop.kind]
        if not isinstance(value, list) or len(value) != len(fields):
            raise _invalid_argument(
                message=f"{name} must be [{', '.join(fields)}]",
                hint="Pass a JSON list of 0-based indexes, such as [0, 2].",
            )
        index = Prop("int", 0, None)
        return [
            _scalar_to_live(f"{name} {field}", index, item)
            for field, item in zip(fields, value, strict=True)
        ]
    if prop.kind in ("int_list", "float_list"):
        if not isinstance(value, list):
            raise _invalid_argument(message=f"{name} must be a JSON list", hint="Pass [1, 2].")
        item = Prop(prop.kind.removesuffix("_list"), prop.low, prop.high)
        return [_scalar_to_live(f"{name} item", item, entry) for entry in value]
    if prop.kind == "any":
        if value is not None and not isinstance(value, (bool, int, float, str)):
            raise _invalid_argument(message=f"{name} must be a JSON scalar", hint="Pass 1 or a.")
        return value
    return _scalar_to_live(name, prop, value)


def _serialize(value: Any) -> Any:
    """JSON-safe form of a Live return value: scalars, lists, and Live objects as dicts."""
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if hasattr(value, "name"):
        found = {"class": type(value).__name__, "name": str(value.name)}
        if hasattr(value, "note"):  # a DrumPad
            found["note"] = int(value.note)
        return found
    if hasattr(value, "__iter__"):
        return [_serialize(item) for item in value]
    # Value objects such as BeatTime, SmpteTime or PitchClassAndOctave.
    fields: dict[str, Any] = {"class": type(value).__name__}
    for field in dir(value):
        try:
            raw = getattr(value, field)
        except RuntimeError:
            continue
        if not field.startswith("_") and isinstance(raw, (bool, int, float, str)):
            fields[field] = raw
    return fields


def _from_live(prop: Prop, raw: Any) -> Any:
    if prop.kind == "enum":
        by_value = {v: k for k, v in _enum_values(prop).items()}
        return by_value.get(int(raw), int(raw))
    if prop.kind == "bool":
        return bool(raw)
    if prop.kind in ("int", "rgb"):
        return int(raw)
    if prop.kind == "str":
        return str(raw)
    if prop.kind in ("list", "object", "int_list", "float_list"):
        return _serialize(raw)
    return float(raw)


def _table(target: dict[str, Any]) -> str:
    return KIND_TABLES.get(target["kind"], target["kind"])


def _qualified(holder: str, name: str) -> str:
    return f"{holder}.{name}" if holder else name


def _has(holder: Any, name: str) -> bool:
    """hasattr that counts Live's RuntimeError on read (e.g. a non-group track's fold state)."""
    try:
        return hasattr(holder, name)
    except RuntimeError:
        return True


def _item_at(items: Any, index: int, name: str, hint: str) -> Any:
    found = list(items or [])
    if not 0 <= index < len(found):
        raise _invalid_argument(message=f"{name} out of range: {index}", hint=hint)
    return found[index]


class LiveBackendLomExtendedMixin:
    # ---- generic whitelisted properties ----

    def _lom_target(self, target: dict[str, Any]) -> Any:
        kind = target["kind"]
        song = self._ctx._song()
        if kind == "song":
            return song
        if kind == "application":
            return self._ctx._application()
        if kind == "track":
            return self._ctx._track_at(target["track"])
        if kind == "return_track":
            return self._ctx._track_at(("return", target["track"]))
        if kind == "master_track":
            return self._ctx._track_at(MAIN_TRACK_LOCATOR)
        if kind == "scene":
            return self._ctx._scene_at(target["scene"])
        if kind == "clip":
            return self._ctx.services.tracks_clips._require_session_clip(
                target["track"], target["clip"], action="changing it"
            )
        if kind == "clip_slot":
            slots = self._ctx._track_at(target["track"]).clip_slots
            return _item_at(slots, target["clip"], "clip slot", "See 'scenes list'.")
        if kind == "arrangement_clip":
            clips = getattr(self._ctx._track_at(target["track"]), "arrangement_clips", None)
            hint = "See 'arrangement clip list'."
            return _item_at(clips, target["clip"], "arrangement clip", hint)
        if kind == "take_lane":
            lanes = getattr(self._ctx._track_at(target["track"]), "take_lanes", None)
            return _item_at(lanes, target["index"], "take lane", "See 'track take-lanes list'.")
        if kind == "groove":
            grooves = getattr(getattr(song, "groove_pool", None), "grooves", None)
            return _item_at(grooves, target["index"], "groove", "See 'groove list'.")
        if kind == "cue_point":
            cues = getattr(song, "cue_points", None)
            return _item_at(cues, target["index"], "cue point", "See 'arrangement locator list'.")
        if kind == "browser":
            return self._ctx.services.browser._browser()
        if kind == "tuning_system":
            tuning = getattr(song, "tuning_system", None)
            if tuning is None:
                raise _invalid_argument(
                    message="The set has no tuning system", hint="Load a tuning in Live first."
                )
            return tuning
        if kind == "envelope":
            clip = self._ctx.services.tracks_clips._require_session_clip(
                target["track"], target["clip"], action="reading its envelope"
            )
            param = self._ctx._parameter_at(target["track"], target["device"], target["parameter"])
            envelope = clip.automation_envelope(param)
            if envelope is None:
                raise _invalid_argument(
                    message="The clip has no envelope for that parameter",
                    hint="Write one with 'clip envelope set'.",
                )
            return envelope
        device = self._ctx._device_at(target["track"], target["device"])
        if kind == "device":
            return device
        if kind == "parameter":
            hint = "See 'device parameters list'."
            return _item_at(device.parameters, target["parameter"], "parameter", hint)
        if kind == "simpler":
            if not hasattr(device, "playback_mode"):
                raise _invalid_argument(message="Device is not a Simpler", hint="Target Simpler.")
            return device
        chains = self._ctx.services.device_racks._require_rack_device(device)
        if kind == "chain":
            chain_list = list(chains)
            index = target["chain"]
            if not 0 <= index < len(chain_list):
                raise _invalid_argument(
                    message=f"chain out of range: {index}", hint="See 'device chains list'."
                )
            return chain_list[index]
        pads = list(getattr(device, "drum_pads", []) or [])
        note = target["note"]
        if not pads or not 0 <= note < len(pads):
            raise _invalid_argument(
                message="Device has no drum pad for that note",
                hint="Target a Drum Rack, note 0..127.",
            )
        return pads[note]

    @staticmethod
    def _lom_holder(obj: Any, holder: str) -> Any:
        return getattr(obj, holder, None) if holder else obj

    def lom_get(self, target: dict[str, Any]) -> dict[str, Any]:
        obj = self._lom_target(target)
        values: dict[str, Any] = {}
        for name, prop in PROPS[_table(target)].items():
            holder = self._lom_holder(obj, prop.holder)
            try:
                raw = getattr(holder, name, None)
                if prop.parameter and raw is not None:
                    raw = getattr(raw, "value", None)
            except RuntimeError:
                # Live refuses some reads for this object: pitch on a MIDI clip, fold state
                # on a track that is not a group, drum pads on a rack that has none.
                continue
            if raw is not None:
                values[name] = _from_live(prop, raw)
        return {"target": target, "values": values}

    def lom_set(self, target: dict[str, Any], prop_name: str, value: Any) -> dict[str, Any]:
        kind = target["kind"]
        prop = PROPS[_table(target)].get(prop_name)
        if prop is None or prop.read_only:
            writable = sorted(n for n, p in PROPS[_table(target)].items() if not p.read_only)
            raise _invalid_argument(
                message=f"{kind} has no writable property '{prop_name}'",
                hint=f"Use one of: {', '.join(writable)}",
            )
        obj = self._lom_target(target)
        if kind == "track" and prop_name == "fold_state" and not getattr(obj, "is_foldable", False):
            raise _invalid_argument(
                message="Track is not a group track", hint="Fold a group track."
            )
        holder = self._lom_holder(obj, prop.holder)
        if holder is None or not _has(holder, prop_name):
            raise _not_supported_by_live_api(
                message=f"{kind}.{prop_name} is not available on this object in Live API",
                hint="Check the device type, or use a newer Live version.",
            )
        live_value = _to_live(prop_name, prop, value)
        try:
            if prop.parameter:
                getattr(holder, prop_name).value = float(live_value)
                now = getattr(holder, prop_name).value
            else:
                setattr(holder, prop_name, live_value)
                now = getattr(holder, prop_name)
        except RuntimeError as error:
            # Live refuses values the object's state does not allow, e.g. a one-chain Rack mixer.
            raise _invalid_argument(
                message=f"Live refused {kind}.{prop_name}: {error}",
                hint="Check the target's current state in Live and retry.",
            ) from error
        return {
            "target": target,
            "prop": prop_name,
            "value": _from_live(prop, now),
            "undo": prop.undo,
        }

    def lom_call(self, target: dict[str, Any], method_name: str, args: list[Any]) -> dict[str, Any]:
        return self._lom_invoke(target, method_name, args, read_only=False)

    def lom_query(
        self, target: dict[str, Any], method_name: str, args: list[Any]
    ) -> dict[str, Any]:
        return self._lom_invoke(target, method_name, args, read_only=True)

    def _lom_invoke(
        self, target: dict[str, Any], method_name: str, args: list[Any], *, read_only: bool
    ) -> dict[str, Any]:
        kind = target["kind"]
        methods = METHODS[_table(target)]
        method = methods.get(method_name)
        if read_only and method is not None and not method.read_only:
            raise _invalid_argument(
                message=f"{kind}.{method_name} changes Live state",
                hint="Use 'lom call' for methods that change Live.",
            )
        if method is None:
            allowed = sorted(n for n, m in methods.items() if m.read_only or not read_only)
            raise _invalid_argument(
                message=f"{kind} has no callable method '{method_name}'",
                hint=f"Use one of: {', '.join(allowed)}",
            )
        most = len(method.params)
        least = most - method.optional
        if not least <= len(args) <= most:
            count = str(most) if least == most else f"{least}..{most}"
            raise _invalid_argument(
                message=f"{method_name} takes {count} argument(s), got {len(args)}",
                hint="Pass the arguments in order after the method name.",
            )
        params = method.params[: len(args)]
        live_args = [
            _to_live(f"{method_name} argument {position}", param, value)
            for position, (param, value) in enumerate(zip(params, args, strict=True), start=1)
        ]
        obj = self._lom_target(target)
        live_args = [
            self._lom_argument(obj, param, value, raw)
            for param, value, raw in zip(params, live_args, args, strict=True)
        ]
        function, call_args = self._lom_function(target, obj, method_name, method, live_args)
        try:
            result = function(*call_args)
        except RuntimeError as error:
            # Live refuses calls the object's state does not allow, e.g. a Rack at its macro limit.
            raise _invalid_argument(
                message=f"Live refused {kind}.{method_name}: {error}",
                hint="Check the target's current state in Live and retry.",
            ) from error
        return {"target": target, "method": method_name, "args": args, "result": _serialize(result)}

    def _lom_argument(self, obj: Any, param: Prop, value: Any, raw: Any) -> Any:
        if param.enum:
            # Live functions take the enum member itself.
            enum_class = _live_attr(param.enum)
            return getattr(enum_class, raw, value) if enum_class else value
        if param.kind == "parameter":
            hint = "See 'device parameters list'."
            return _item_at(getattr(obj, "parameters", None), value, "parameter", hint)
        if param.kind == "clip_slot":
            slots = self._ctx._track_at(value[0]).clip_slots
            return _item_at(slots, value[1], "clip slot", "See 'scenes list'.")
        if param.kind == "device_parameter":
            return self._ctx._parameter_at(*value)
        if param.kind == "browser_item":
            return self._browser_item(value)
        return value

    def _browser_item(self, target: str) -> Any:
        """A browser item by URI (contains ':') or by browser path, as 'browser load' accepts."""
        browser = self._ctx.services.browser
        if ":" in target:
            item = browser._find_browser_item_by_uri(target)
            if item is None:
                raise _invalid_argument(
                    message=f"Browser item with URI '{target}' not found",
                    hint="Find a URI with 'browser search'.",
                )
            return item
        return browser._resolve_browser_path(target)

    def _lom_function(
        self, target: dict[str, Any], obj: Any, method_name: str, method: Method, live_args: list
    ) -> tuple[Any, tuple[Any, ...]]:
        kind = target["kind"]
        if method.conversion:
            function = getattr(_live_attr("Conversions"), method_name, None)
            subject = () if kind == "song" else (obj,)
            call_args = (self._ctx._song(), *subject, *live_args)
        else:
            function = getattr(self._lom_holder(obj, method.holder), method_name, None)
            call_args = tuple(live_args)
        if kind == "envelope" and method_name == "create_event" and callable(function):
            # Live 12.4 takes one EnvelopeEvent, not (time, value).
            function = functools.partial(create_envelope_event, obj)
        if not callable(function):
            raise _not_supported_by_live_api(
                message=f"{kind}.{method_name} is not available on this object in Live API",
                hint="Check the device type, or use a newer Live version.",
            )
        return function, call_args

    def lom_describe(self, target: dict[str, Any]) -> dict[str, Any]:
        """The whitelist for this object plus the public Live names it does not cover."""
        table = _table(target)
        obj = self._lom_target(target)
        props = {
            name: {
                "kind": p.kind,
                "read_only": p.read_only,
                "holder": p.holder,
                "names": list(p.names),
            }
            for name, p in PROPS[table].items()
        }
        methods = {
            name: {
                "params": [p.kind for p in m.params],
                "optional": m.optional,
                "read_only": m.read_only,
                "holder": m.holder,
            }
            for name, m in METHODS[table].items()
        }
        listed = {_qualified(p.holder, n) for n, p in PROPS[table].items()}
        listed |= {_qualified(m.holder, n) for n, m in METHODS[table].items() if not m.conversion}
        holders = {"", "view"} | {p.holder for p in PROPS[table].values()}
        holders |= {m.holder for m in METHODS[table].values()}
        unlisted = set()
        for holder in holders:
            found = self._lom_holder(obj, holder)
            if found is None:
                continue
            for name in dir(found):
                qualified = _qualified(holder, name)
                if not name.startswith("_") and not name.endswith("_listener"):
                    unlisted.add(qualified)
        missing = [
            name
            for name in sorted(listed)
            if not _has(self._lom_holder(obj, name.rpartition(".")[0]), name.rpartition(".")[2])
        ]
        return {
            "target": target,
            "class": type(obj).__name__,
            "props": props,
            "methods": methods,
            "unlisted": sorted(unlisted - listed - holders),
            # Whitelisted names this object lacks; on the device kind most belong to other types.
            "missing": missing,
        }

    # ---- tracks, scenes, clips ----

    def _song_method(self, name: str) -> Any:
        method = getattr(self._ctx._song(), name, None)
        if not callable(method):
            raise _not_supported_by_live_api(
                message=f"Song.{name} is not available in Live API", hint="Use a newer Live."
            )
        return method

    def tracks_duplicate(self, track: int) -> dict[str, Any]:
        self._ctx._track_at(track)
        self._song_method("duplicate_track")(track)
        count = len(list(self._ctx._song().tracks))
        return {"track": track, "new_track": track + 1, "track_count": count}

    def scenes_duplicate(self, scene: int) -> dict[str, Any]:
        self._ctx._scene_at(scene)
        self._song_method("duplicate_scene")(scene)
        count = len(list(self._ctx._song().scenes))
        return {"scene": scene, "new_scene": scene + 1, "scene_count": count}

    def track_stop_clips(self, track: int) -> dict[str, Any]:
        self._ctx._track_at(track).stop_all_clips()
        return {"track": track, "stopped": True}

    def track_clip_to_arrangement(self, track: int, clip: int, time: float) -> dict[str, Any]:
        clip_obj = self._ctx.services.tracks_clips._require_session_clip(
            track, clip, action="copying it"
        )
        target = self._ctx._track_at(track)
        method = getattr(target, "duplicate_clip_to_arrangement", None)
        if not callable(method):
            raise _not_supported_by_live_api(
                message="Track.duplicate_clip_to_arrangement is not available",
                hint="Use Live 11 or later.",
            )
        method(clip_obj, float(time))
        return {"track": track, "clip": clip, "time": float(time)}

    def _clip_call(self, track: int, clip: int, name: str) -> dict[str, Any]:
        clip_obj = self._ctx.services.tracks_clips._require_session_clip(
            track, clip, action="editing it"
        )
        if bool(getattr(clip_obj, "is_audio_clip", False)):
            if name == "crop":
                # Live 12.4.6's Clip.crop binding rejects session audio clips (TPyHandle<AClip>).
                raise _not_supported_by_live_api(
                    message="clip crop on a session audio clip is not supported by Live API",
                    hint="Crop audio clips in Live's clip view; clip crop works on MIDI clips.",
                )
            raise _invalid_argument(
                message="clip duplicate-loop works on MIDI clips only; this is an audio clip",
                hint="Choose a MIDI clip; Live's duplicate_loop is only available for MIDI clips.",
            )
        getattr(clip_obj, name)()
        return {
            "track": track,
            "clip": clip,
            "length": float(getattr(clip_obj, "length", 0.0)),
        }

    def clip_duplicate_loop(self, track: int, clip: int) -> dict[str, Any]:
        return self._clip_call(track, clip, "duplicate_loop")

    def clip_crop(self, track: int, clip: int) -> dict[str, Any]:
        return self._clip_call(track, clip, "crop")

    # ---- arrangement navigation ----

    def cue_jump(self, direction: str) -> dict[str, Any]:
        song = self._ctx._song()
        if direction not in ("next", "prev"):
            raise _invalid_argument(message="direction must be next or prev", hint="next|prev")
        if not getattr(song, f"can_jump_to_{direction}_cue", False):
            raise _invalid_argument(
                message=f"No {direction} locator from the playhead", hint="Add locators first."
            )
        getattr(song, f"jump_to_{direction}_cue")()
        return {"direction": direction, "time": float(song.current_song_time)}

    def song_jump_by(self, beats: float) -> dict[str, Any]:
        song = self._ctx._song()
        self._song_method("jump_by")(float(beats))
        return {"beats": float(beats), "time": float(song.current_song_time)}

    def song_reenable_automation(self) -> dict[str, Any]:
        self._song_method("re_enable_automation")()
        return {"reenabled": True}

    # ---- racks and parameters ----

    def chain_insert(self, track: Any, device: Any, index: int | None) -> dict[str, Any]:
        rack = self._ctx._device_at(track, device)
        chains = self._ctx.services.device_racks._require_rack_device(rack)
        if not callable(getattr(rack, "insert_chain", None)):
            raise _not_supported_by_live_api(
                message="RackDevice.insert_chain is not available", hint="Use Live 12.3 or later."
            )
        count = len(list(chains))
        if index is None:
            rack.insert_chain()
        else:
            if not 0 <= index <= count:
                raise _invalid_argument(
                    message=f"index must be 0..{count}", hint="Omit index to append."
                )
            rack.insert_chain(index)
        return {"device": device, "chain_count": len(list(rack.chains))}

    def rack_variation(
        self, track: Any, device: Any, action: str, index: int | None
    ) -> dict[str, Any]:
        rack = self._ctx._device_at(track, device)
        self._ctx.services.device_racks._require_rack_device(rack)
        methods = {
            "store": "store_variation",
            "recall": "recall_selected_variation",
            "delete": "delete_selected_variation",
        }
        if action not in methods:
            raise _invalid_argument(
                message="action must be store, recall or delete", hint="Pass one of those actions."
            )
        if action != "store" and index is None:
            raise _invalid_argument(message=f"{action} needs an index", hint="Pass index.")
        if index is not None:
            count = int(getattr(rack, "variation_count", 0))
            if not 0 <= index < count:
                raise _invalid_argument(
                    message=f"variation index must be 0..{count - 1}",
                    hint="Store a variation first.",
                )
            rack.selected_variation_index = index
        getattr(rack, methods[action])()
        return {
            "device": device,
            "action": action,
            "variation_count": int(getattr(rack, "variation_count", 0)),
        }

    def rack_macros_randomize(self, track: Any, device: Any) -> dict[str, Any]:
        rack = self._ctx._device_at(track, device)
        self._ctx.services.device_racks._require_rack_device(rack)
        rack.randomize_macros()
        return {"device": device, "randomized": True}

    def device_parameter_reset(self, track: Any, device: Any, parameter: int) -> dict[str, Any]:
        param = self._ctx._parameter_at(track, device, parameter)
        default = getattr(param, "default_value", None)
        if default is None:
            raise _not_supported_by_live_api(
                message="Parameter has no default value", hint="Set it explicitly."
            )
        param.value = default
        return {"parameter": parameter, "name": str(param.name), "value": float(param.value)}

    # ---- selection and views (not undo steps) ----

    def view_select(
        self,
        track: Any | None,
        scene: int | None,
        clip: int | None,
        device: Any | None,
    ) -> dict[str, Any]:
        if track is None and scene is None:
            raise _invalid_argument(message="Nothing to select", hint="Pass track and/or scene.")
        # Every target is resolved before the first one is selected.
        scene_obj = self._ctx._scene_at(scene) if scene is not None else None
        track_obj = slot = device_obj = None
        if track is not None:
            track_obj = self._ctx._track_at(track)
            slot = self._ctx._clip_slot_at(track, clip) if clip is not None else None
            device_obj = self._ctx._device_at(track, device) if device is not None else None

        view = self._ctx._song().view
        selected: dict[str, Any] = {}
        if scene_obj is not None:
            view.selected_scene = scene_obj
            selected["scene"] = scene
        if track_obj is not None:
            view.selected_track = track_obj
            selected["track"] = self._ctx._track_field(track)
        if slot is not None:
            view.highlighted_clip_slot = slot
            selected["clip"] = clip
            if slot.has_clip and hasattr(view, "detail_clip"):
                view.detail_clip = slot.clip
        if device_obj is not None:
            view.select_device(device_obj)
            selected["device"] = device
        return {"selected": selected}

    def view_show(self, view_name: str) -> dict[str, Any]:
        if view_name not in _VIEWS:
            raise _invalid_argument(
                message=f"view must be one of {', '.join(_VIEWS)}", hint="Pick a listed view."
            )
        how, live_name = _VIEWS[view_name]
        app_view = self._ctx._application().view
        if how == "focus":
            app_view.focus_view(live_name)
        else:
            app_view.show_view(live_name)
        return {"view": view_name}

    def view_follow_set(self, enabled: bool) -> dict[str, Any]:
        view = self._ctx._song().view
        view.follow_song = bool(enabled)
        return {"follow_song": bool(view.follow_song)}

    # ---- recording (not undo steps) ----

    def record_state_get(self) -> dict[str, Any]:
        song = self._ctx._song()
        state = {flag: bool(getattr(song, flag, False)) for flag in _RECORD_FLAGS}
        state["count_in"] = int(getattr(song, "count_in_duration", 0))
        state["record_mode"] = bool(getattr(song, "record_mode", False))
        state["is_counting_in"] = bool(getattr(song, "is_counting_in", False))
        state["can_capture_midi"] = bool(getattr(song, "can_capture_midi", False))
        return state

    def record_set(self, values: dict[str, Any]) -> dict[str, Any]:
        # Rejected before any flag is set so a combined call never half-applies.
        if "count_in" in values:
            raise _not_supported_by_live_api(
                message="Setting count-in is not supported by Live API (read-only property)",
                hint="Set the count-in in Live's Metronome menu; 'record status' reads it.",
            )
        song = self._ctx._song()
        for flag in _RECORD_FLAGS:
            if flag in values:
                setattr(song, flag, bool(values[flag]))
        return self.record_state_get()

    def capture_midi(self) -> dict[str, Any]:
        song = self._ctx._song()
        if not getattr(song, "can_capture_midi", False):
            raise _invalid_argument(
                message="Nothing to capture: no recent MIDI input",
                hint="Play something on an armed or monitored MIDI track first.",
            )
        song.capture_midi()
        return {"captured": True}
