"""Write the manual tempo of a Live Set.

Only ``Manual`` is written. A set whose tempo is automated keeps playing the
envelope, so writing the manual value there would be a silent no-op; the
operation refuses instead and points at the automation command.
"""

from __future__ import annotations

import xml.etree.ElementTree as ET
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import envelope_events_by_target, parse_number, require, require_value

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


def write_tempo(document: LiveSetDocument, bpm: float) -> dict[str, Any]:
    """Set the set's manual tempo and report the previous effective value."""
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
    manual_element.set("Value", _format_bpm(bpm))
    return {"tempo": bpm, "previous_tempo": previous, "tempo_automated": False}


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
    defaults = [event for event in events if float(event.get("Time", "0")) < 0]
    return len(events) > len(defaults)


def _format_bpm(bpm: float) -> str:
    return f"{bpm:g}"
