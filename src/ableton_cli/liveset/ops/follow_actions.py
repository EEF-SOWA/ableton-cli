"""Write the follow action of one clip in a Live Set.

A clip's ``FollowAction`` block sits directly under its ``MidiClip`` or ``AudioClip``
element. A session clip is addressed by its scene (its ``ClipSlotList`` index) and an
arrangement clip by its start beat (its ``Time``). Only the fields passed are written.
"""

from __future__ import annotations

import math
import xml.etree.ElementTree as ET
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import parse_number, require
from .automation import AutomationScope, _owner

SEQUENCER = "DeviceChain/MainSequencer"
ARRANGEMENT_LANES = ("ClipTimeable", "Sample")
CLIP_TAGS = frozenset({"MidiClip", "AudioClip"})
START_TOLERANCE = 1e-6
# Live's FollowActionA/B enum values, in the order Live's follow action menu lists them.
FOLLOW_ACTIONS = {
    "none": 0,
    "stop": 1,
    "play-again": 2,
    "previous": 3,
    "next": 4,
    "first": 5,
    "last": 6,
    "any": 7,
    "other": 8,
}


def _invalid(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def _format(number: float) -> str:
    return str(int(number)) if float(number).is_integer() else repr(float(number))


def _action(name: str | None) -> str | None:
    if name is None:
        return None
    if name not in FOLLOW_ACTIONS:
        raise _invalid(
            f"unknown follow action {name!r}",
            f"Use one of: {', '.join(FOLLOW_ACTIONS)}.",
        )
    return str(FOLLOW_ACTIONS[name])


def _chance(name: str, value: float | None) -> str | None:
    if value is None:
        return None
    if not 0 <= value <= 100:
        raise _invalid(f"{name} must be between 0 and 100, got {value}", "Pass a percent.")
    return _format(value)


def _time(value: float | None) -> str | None:
    if value is None:
        return None
    if not math.isfinite(value) or value < 0:
        raise _invalid(
            f"follow time must be a finite number >= 0, got {value}", "Pass a length in beats."
        )
    return _format(value)


def _flag(value: bool | None) -> str | None:
    return None if value is None else str(value).lower()


def _clip(
    document: LiveSetDocument, owner: ET.Element, scene: int | None, start: float | None
) -> ET.Element:
    if scene is not None:
        slots = owner.findall(f"{SEQUENCER}/ClipSlotList/ClipSlot")
        if not 0 <= scene < len(slots):
            raise _invalid(
                f"scene index out of range: {scene}",
                f"Use a scene index from 'set inspect' (0..{len(slots) - 1}).",
            )
        candidates = slots[scene].findall("ClipSlot/Value/*")
    else:
        candidates = [
            clip
            for lane in ARRANGEMENT_LANES
            for clip in owner.findall(f"{SEQUENCER}/{lane}/ArrangerAutomation/Events/*")
            if clip.tag in CLIP_TAGS
            and abs(
                parse_number(document, clip.get("Time", ""), element=f"{clip.tag}@Time", kind=float)
                - start
            )
            < START_TOLERANCE
        ]
    if len(candidates) != 1:
        raise _invalid(
            f"expected one clip at the selected position, found {len(candidates)}",
            "Pick a scene or arrangement start that holds exactly one clip; see 'set inspect'.",
        )
    return candidates[0]


def write_follow_action(
    document: LiveSetDocument,
    scope: AutomationScope,
    *,
    scene: int | None,
    start: float | None,
    action_a: str | None = None,
    action_b: str | None = None,
    chance_a: float | None = None,
    chance_b: float | None = None,
    time: float | None = None,
    linked: bool | None = None,
    enabled: bool | None = None,
) -> dict[str, Any]:
    updates = {
        "FollowActionA": _action(action_a),
        "FollowActionB": _action(action_b),
        "FollowChanceA": _chance("chance_a", chance_a),
        "FollowChanceB": _chance("chance_b", chance_b),
        "FollowTime": _time(time),
        "IsLinked": _flag(linked),
        "FollowActionEnabled": _flag(enabled),
    }
    updated = [tag for tag, value in updates.items() if value is not None]
    if not updated:
        raise _invalid(
            "no follow-action option given",
            "Pass at least one follow-action option, such as --action-a or --chance-a.",
        )
    owner, scope_payload = _owner(document, scope)
    clip = _clip(document, owner, scene, start)
    block = require(document, clip, "FollowAction", where=clip.tag)
    for tag in updated:
        require(document, block, tag, where="FollowAction").set("Value", updates[tag])
    return {
        "scope": scope_payload,
        "scene": scene,
        "start": start,
        "clip": clip.tag,
        "updated": updated,
    }
