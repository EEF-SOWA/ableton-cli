"""Write the manual tempo of a Live Set.

``Manual`` and the tempo envelope's initial event are written; Live plays the
event, so writing only ``Manual`` would be a silent no-op. A set whose tempo is
automated (more than the initial event) is refused, pointing at the
automation command.

With ``keep_seconds`` every arrangement clip, locator and automation event is
moved so it stays at the same time in seconds around an anchor beat.
"""

from __future__ import annotations

import math
import xml.etree.ElementTree as ET
from collections.abc import Callable
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import (
    envelope_events_by_target,
    parse_number,
    require,
    require_value,
    track_name,
)

#: Live's tempo range; the Remote Script validates the same bounds.
MIN_BPM = 20.0
MAX_BPM = 999.0

TEMPO_PATH = "MainTrack/DeviceChain/Mixer/Tempo"


def _invalid(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def write_tempo(
    document: LiveSetDocument,
    bpm: float,
    *,
    keep_seconds: bool = False,
    anchor_beat: float = 0.0,
    anchor_to: float | None = None,
) -> dict[str, Any]:
    """Set the set's tempo and report the previous effective value."""
    if not MIN_BPM <= bpm <= MAX_BPM:
        raise _invalid(
            f"bpm must be in [{MIN_BPM:g}, {MAX_BPM:g}], got {bpm:g}",
            "Pass a tempo inside Live's supported range.",
        )
    parameter = require(document, document.live_set, TEMPO_PATH, where="")
    events = _tempo_events(document, parameter)
    if _is_automated(events):
        raise _invalid(
            "tempo is automated in this set, so the manual value would not change playback",
            (
                "Remove the tempo envelope in Live, or shape it with "
                "'set automation write --main --target mixer.tempo'."
            ),
        )
    manual = require_value(document, parameter, "Manual", where=TEMPO_PATH)
    previous = _effective_tempo(document, events, manual)
    manual_element = parameter.find("Manual")
    assert manual_element is not None  # require_value already asserted this
    summary: dict[str, Any] = {"tempo": bpm, "previous_tempo": previous, "tempo_automated": False}
    if keep_seconds:
        target = anchor_beat if anchor_to is None else anchor_to
        # NaN slips past the beat-0 check in _apply_moves and would write "nan" times.
        if not (math.isfinite(anchor_beat) and math.isfinite(target)):
            raise _invalid(
                "--anchor-beat and --anchor-to must be finite numbers",
                "Pass finite beat values.",
            )
        summary.update(_retime_arrangement(document, previous, bpm, anchor_beat, target))
    manual_element.set("Value", _format_bpm(bpm))
    for event in events:
        event.set("Value", _format_bpm(bpm))
    return summary


def _effective_tempo(document: LiveSetDocument, events: list[ET.Element], manual: str) -> float:
    """The value Live plays now: the envelope default if one exists, else ``Manual``."""
    defaults = [event for event in events if float(event.get("Time", "0")) < 0]
    if not defaults:
        return parse_number(document, manual, element=f"{TEMPO_PATH}/Manual", kind=float)
    raw = defaults[0].get("Value", manual)
    return parse_number(document, raw, element=f"{TEMPO_PATH}/Envelope/Default", kind=float)


def _tempo_events(document: LiveSetDocument, parameter: ET.Element) -> list[ET.Element]:
    target = require(document, parameter, "AutomationTarget", where=TEMPO_PATH).get("Id", "")
    return envelope_events_by_target(document.root).get(target, [])


def _is_automated(events: list[ET.Element]) -> bool:
    # Only the initial event is a plain default; any other event is real automation.
    return len(events) > 1


_CLIP_LANES = (
    "DeviceChain/MainSequencer/Sample/ArrangerAutomation/Events/AudioClip",
    "DeviceChain/MainSequencer/ClipTimeable/ArrangerAutomation/Events/MidiClip",
    "TakeLanes/TakeLanes/TakeLane/ClipAutomation/Events/*",
)


def _retime_arrangement(
    document: LiveSetDocument,
    old_bpm: float,
    new_bpm: float,
    anchor_beat: float,
    anchor_to: float,
) -> dict[str, Any]:
    """Move arrangement clips, locators and automation so they keep their time in seconds."""

    def move(old: float) -> float:
        return anchor_to + (old - anchor_beat) * new_bpm / old_bpm

    # (element, attribute, old beat): computed in full first so a refusal writes nothing.
    edits: list[tuple[ET.Element, str, float]] = []
    counts = {"audio_clips": 0, "midi_clips": 0, "locators": 0, "automation_events": 0}
    warped: list[dict[str, str]] = []
    # MIDI and warped clips play their content in beats, so they keep their beat length.
    locked: list[tuple[float, list[tuple[ET.Element, float]]]] = []
    # Old and new (start, end) per lane: keeping beat lengths while a slower tempo pulls
    # starts together can overlap neighbours.
    lanes: list[tuple[list[tuple[float, float]], list[tuple[float, float]]]] = []
    for track in document.live_set.findall("Tracks/*"):
        for lane in _CLIP_LANES:
            old_spans: list[tuple[float, float]] = []
            spans: list[tuple[float, float]] = []
            lanes.append((old_spans, spans))
            for clip in track.findall(lane):
                where = f"{track.tag}/{clip.tag}"
                time = _beat(document, clip.get("Time", ""), where)
                edits.append((clip, "Time", time))
                bounds = []
                for tag in ("CurrentStart", "CurrentEnd"):
                    element = require(document, clip, tag, where=where)
                    raw = require_value(document, clip, tag, where=where)
                    bounds.append((element, _beat(document, raw, f"{where}/{tag}")))
                is_midi = clip.tag == "MidiClip"
                counts["midi_clips" if is_midi else "audio_clips"] += 1
                end = bounds[1][1]
                old_spans.append((time, end))
                if is_midi or require_value(document, clip, "IsWarped", where=where) == "true":
                    locked.append((time, bounds))
                    spans.append((move(time), end + move(time) - time))
                    if not is_midi:
                        name = require_value(document, clip, "Name", where=where)
                        warped.append({"track": track_name(document, track), "clip": name})
                else:
                    edits.extend((element, "Value", old) for element, old in bounds)
                    spans.append((move(time), move(end)))
    for locator in document.live_set.findall("Locators/Locators/Locator"):
        element = require(document, locator, "Time", where="Locator")
        raw = require_value(document, locator, "Time", where="Locator")
        edits.append((element, "Value", _beat(document, raw, "Locator/Time")))
        counts["locators"] += 1
    for events in envelope_events_by_target(document.root).values():
        for event in events:
            time = _beat(document, event.get("Time", ""), f"{event.tag}@Time")
            if time >= 0:  # the initial event (Time -63072000) is not on the timeline
                edits.append((event, "Time", time))
                counts["automation_events"] += 1
    overlaps = sum(_overlaps(new) - _overlaps(old) for old, new in lanes)
    if overlaps > 0:
        raise _invalid(
            f"{overlaps} arrangement clips would overlap their neighbour after the move",
            "MIDI and warped clips keep their beat length; shorten them or space them out first.",
        )
    _apply_moves(edits, move)
    for time, bounds in locked:
        # Shift the bounds by the beats Time moved, so the length stays.
        shift = move(time) - time
        for element, old in bounds:
            element.set("Value", _format_beat(old + shift))
    warnings = []
    if counts["midi_clips"]:
        warnings.append(
            "MIDI clips keep their length in beats; only their start was moved, "
            "so notes play at the new tempo."
        )
    if warped:
        warnings.append(
            "Warped audio clips keep their length in beats and follow the new tempo; "
            "only their start was moved."
        )
    return {
        "keep_seconds": True,
        "anchor_beat": anchor_beat,
        "anchor_to": anchor_to,
        **{f"moved_{key}": value for key, value in counts.items()},
        "warped_clips": warped,
        "warnings": warnings,
    }


def _overlaps(spans: list[tuple[float, float]]) -> int:
    ordered = sorted(spans)
    return sum(
        1 for (_, end), (start, _) in zip(ordered, ordered[1:], strict=False) if end > start + 1e-9
    )


def _apply_moves(
    edits: list[tuple[ET.Element, str, float]], move: Callable[[float], float]
) -> None:
    moved = [(element, attribute, move(old)) for element, attribute, old in edits]
    negative = [new for _, _, new in moved if new < 0]
    if negative:
        raise _invalid(
            f"{len(negative)} times would land before beat 0 (lowest {min(negative):g})",
            "Raise --anchor-to, or lower --anchor-beat, so everything stays at or after beat 0.",
        )
    for element, attribute, new in moved:
        element.set(attribute, _format_beat(new))


def _beat(document: LiveSetDocument, raw: str, where: str) -> float:
    return parse_number(document, raw, element=where, kind=float)


def _format_beat(beat: float) -> str:
    return str(int(beat)) if beat.is_integer() else repr(beat)


def _format_bpm(bpm: float) -> str:
    return f"{bpm:g}"
