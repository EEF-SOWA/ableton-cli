"""Map Live's built-in Max for Live LFO to a parameter in a Live Set file.

The LFO stores each map slot as four MxDIdRef entries in its IdRefList. They
name objects inside the device patch and point at the target parameter through
the LomId that Live gives the parameter element. Writing both restores the
mapping when Live opens the set.
"""

from __future__ import annotations

import xml.etree.ElementTree as ET
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import parse_number, require
from .automation import AutomationScope, _owner, _parameter

LFO_PATCH = "Devices/Audio Effects/LFO/Ableton Folder Info/LFO.amxd"
#: Patch object prefixes of LFO map slots 1-8, recorded from sets saved by Live 12.4.
LFO_SLOT_PREFIXES = (
    "obj-7.1",
    "obj-23::obj-1.1",
    "obj-23::obj-3.1",
    "obj-23::obj-4.1",
    "obj-23::obj-5.1",
    "obj-23::obj-6.1",
    "obj-23::obj-8.1",
    "obj-23::obj-9.1",
)
#: (object suffix, property, points at the target) for the four entries of one slot.
_SLOT_REFS = (
    ("::obj-16::obj-5", "id", True),
    ("::obj-16::obj-130", "", True),
    ("::obj-10", "", True),
    ("::obj-5", "", False),
)


def _invalid(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def _lfo_device(owner: ET.Element, device_index: int) -> ET.Element:
    devices = owner.findall("DeviceChain/DeviceChain/Devices/*")
    if not 0 <= device_index < len(devices):
        raise _invalid(
            f"device index out of range: {device_index}",
            "Use a top-level device index from 'set inspect'.",
        )
    device = devices[device_index]
    patch = device.find("PatchSlot/Value/MxPatchRef/FileRef/RelativePath")
    if patch is None or patch.get("Value") != LFO_PATCH:
        raise _invalid(
            f"device {device_index} is not Live's built-in LFO",
            "Pick the LFO (Max for Live) device index from 'set inspect'. "
            "Other modulators are not supported.",
        )
    return device


def _lom_id(document: LiveSetDocument, parameter: ET.Element) -> int:
    element = require(document, parameter, "LomId", where=parameter.tag)
    where = f"{parameter.tag}/LomId"
    current = parse_number(document, element.get("Value", "0"), element=where, kind=int)
    if current:
        return current
    used = 0
    for node in document.root.iter():
        if node.tag in {"LomId", "LomIdView"}:
            raw = node.get("Value", "0")
            used = max(used, parse_number(document, raw, element=node.tag, kind=int))
        # List wrappers such as <DevicesListWrapper LomId="3"/> share the ID space.
        attribute = node.get("LomId")
        if attribute is not None:
            where = f"{node.tag}@LomId"
            used = max(used, parse_number(document, attribute, element=where, kind=int))
    new_id = used + 1
    element.set("Value", str(new_id))
    return new_id


def _ref_name(ref: ET.Element) -> str:
    name = ref.find("Name")
    return name.get("Value", "") if name is not None else ""


def map_lfo(
    document: LiveSetDocument,
    scope: AutomationScope,
    device_index: int,
    slot: int,
    target_scope: AutomationScope,
    target: str,
) -> dict[str, Any]:
    if not 1 <= slot <= len(LFO_SLOT_PREFIXES):
        raise _invalid(f"LFO map slot must be 1-8, got {slot}", "Pass --slot 1..8.")
    owner, scope_payload = _owner(document, scope)
    device = _lfo_device(owner, device_index)
    target_owner, target_payload = _owner(document, target_scope)
    parameter, label = _parameter(document, target_owner, target_scope, target)
    refs = require(document, device, "IdRefList/IdRefList", where=device.tag)
    lom_id = _lom_id(document, parameter)

    prefix = LFO_SLOT_PREFIXES[slot - 1]
    stale = [ref for ref in refs if _ref_name(ref).startswith(prefix + "::")]
    for ref in stale:
        refs.remove(ref)
    for suffix, prop, points_at_target in _SLOT_REFS:
        ref = ET.SubElement(refs, "MxDIdRef")
        ET.SubElement(ref, "Name", Value=prefix + suffix)
        ET.SubElement(ref, "LomId", Value=str(lom_id if points_at_target else 0))
        ET.SubElement(ref, "Property", Value=prop)
    for index, ref in enumerate(refs):
        ref.set("Id", str(index))

    return {
        "scope": scope_payload,
        "device_index": device_index,
        "slot": slot,
        "target_scope": target_payload,
        "target": target,
        "parameter": label,
        "replaced": bool(stale),
    }
