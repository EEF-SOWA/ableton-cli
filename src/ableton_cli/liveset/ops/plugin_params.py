"""Read and fill the parameter slots that Live's Configure uses for a plug-in device.

A plug-in device keeps a fixed ``ParameterList``: 128 ``PluginFloatParameter``
slots for VST2 and VST3, plus 128 ``PluginEnumParameter`` slots for Audio Units
(indexed and boolean AU parameters). A free slot has ``ParameterId`` -1 and
``VisualIndex`` 1073741823. Configure writes the plug-in's parameter ID, its
name and the next ``VisualIndex`` into a free slot; the slot's existing
``AutomationTarget`` makes it automatable, so no new global ID is allocated.

Live trusts the slot's ``Manual`` value for VST2 and AU parameters, so it is set
to the parameter's value in the state saved in the set (see ``plugin_scan``).
"""

from __future__ import annotations

import plistlib
import struct
import xml.etree.ElementTree as ET
from dataclasses import dataclass, replace
from pathlib import Path
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import parse_number, require, require_value, schema_unsupported
from ..plugin_scan import (
    PluginParameter,
    Vst2Export,
    au_preset_state,
    load_failed,
    parse_fxp,
    parse_vstpreset,
    require_macos,
    scan_au,
    scan_vst2,
    scan_vst3,
    vst2_preset_state,
)
from ..plugins_db import plugin_module_known, vst3_module_path
from .automation import AutomationScope, _owner

UNSET_ID = "-1"
FLOAT_SLOT = "PluginFloatParameter"
ENUM_SLOT = "PluginEnumParameter"
_PLUGIN_DEVICE_TAGS = frozenset({"PluginDevice", "AuPluginDevice"})
_PARAMS_HINT = "Pass a parameter ID or exact name from 'set plugins params --available'."
_VST2_BANK_CHUNK = int.from_bytes(b"FBCh", "big")
_VST2_PROGRAM_CHUNK = int.from_bytes(b"FPCh", "big")
_VST2_LITTLE_ENDIAN = "2"
_VST2_FOLDERS = ("/Library/Audio/Plug-Ins/VST", "~/Library/Audio/Plug-Ins/VST")


def _invalid(message: str, hint: str, **details: Any) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
        details=details or None,
    )


@dataclass(frozen=True, slots=True)
class PluginIdentity:
    format: str
    name: str
    class_id: bytes | None = None
    module: Path | None = None
    unique_id: int | None = None
    component: tuple[int, int, int] | None = None
    #: The VST2 chunk or AU class info saved in the set.
    state: bytes | None = None
    #: False for a VST2 program chunk, which loads into the current program.
    bank: bool = True
    #: VST2 parameter values saved in the set when the plug-in does not use chunks.
    values: tuple[float, ...] | None = None


def plugin_device(owner: ET.Element, device_index: int) -> ET.Element:
    devices = owner.findall("DeviceChain/DeviceChain/Devices/*")
    if not 0 <= device_index < len(devices):
        raise _invalid(
            f"device index out of range: {device_index}",
            "Use a top-level device index from 'set inspect'.",
        )
    device = devices[device_index]
    if device.tag not in _PLUGIN_DEVICE_TAGS:
        raise _invalid(
            f"device {device_index} is a {device.tag}, not a plug-in",
            "Pick a VST2, VST3 or Audio Unit device index from 'set inspect'.",
        )
    return device


def _int_value(document: LiveSetDocument, parent: ET.Element, path: str, where: str) -> int:
    raw = require_value(document, parent, path, where=where)
    return parse_number(document, raw, element=f"{where}/{path}", kind=int)


def _buffer(document: LiveSetDocument, preset: ET.Element, where: str) -> bytes:
    raw = "".join(require(document, preset, "Buffer", where=where).itertext()).split()
    try:
        return bytes.fromhex("".join(raw))
    except ValueError as exc:
        raise schema_unsupported(document, f"{where}/Buffer", "Buffer is not hex") from exc


def _vst2_state(document: LiveSetDocument, info: ET.Element, where: str) -> dict[str, Any]:
    preset = info.find("Preset/VstPreset")
    if preset is None:
        return {}
    where = f"{where}/Preset/VstPreset"
    kind = _int_value(document, preset, "Type", where)
    buffer = _buffer(document, preset, where)
    if kind in (_VST2_BANK_CHUNK, _VST2_PROGRAM_CHUNK):
        return {"state": buffer, "bank": kind == _VST2_BANK_CHUNK}
    count = _int_value(document, preset, "ParameterCount", where)
    if count < 0:
        raise schema_unsupported(document, f"{where}/ParameterCount", "ParameterCount is negative")
    byte_order = preset.find("ByteOrder")
    order = (
        "<" if byte_order is not None and byte_order.get("Value") == _VST2_LITTLE_ENDIAN else ">"
    )
    if len(buffer) < 4 * count:
        raise schema_unsupported(
            document, f"{where}/Buffer", "Buffer is shorter than its parameters"
        )
    return {"values": struct.unpack(f"{order}{count}f", buffer[len(buffer) - 4 * count :])}


def plugin_identity(document: LiveSetDocument, device: ET.Element) -> PluginIdentity:
    info = require(document, device, "PluginDesc/*", where=device.tag)
    where = f"{device.tag}/PluginDesc/{info.tag}"
    if info.tag == "Vst3PluginInfo":
        fields = [_int_value(document, info, f"Uid/Fields.{i}", where) for i in range(4)]
        return PluginIdentity(
            format="vst3",
            name=require_value(document, info, "Name", where=where),
            class_id=b"".join((field & 0xFFFFFFFF).to_bytes(4, "big") for field in fields),
        )
    if info.tag == "VstPluginInfo":
        return PluginIdentity(
            format="vst2",
            name=require_value(document, info, "PlugName", where=where),
            module=Path(require_value(document, info, "Path", where=where)),
            unique_id=_int_value(document, info, "UniqueId", where),
            **_vst2_state(document, info, where),
        )
    if info.tag == "AuPluginInfo":
        component_type, subtype, manufacturer = (
            _int_value(document, info, tag, where) & 0xFFFFFFFF
            for tag in ("ComponentType", "ComponentSubType", "ComponentManufacturer")
        )
        preset = info.find("Preset/AuPreset")
        return PluginIdentity(
            format="au",
            name=require_value(document, info, "Name", where=where),
            component=(component_type, subtype, manufacturer),
            state=None if preset is None else _buffer(document, preset, f"{where}/Preset/AuPreset"),
        )
    raise _invalid(
        f"unsupported plug-in format {info.tag}",
        "Only VST2, VST3 and Audio Unit devices have configurable parameters.",
    )


def require_loadable_vst2(module: Path, db: Path | None) -> None:
    """A VST2 bundle runs inside this process, so only load one Live would load too."""
    require_macos()
    try:
        resolved = module.resolve(strict=True)
    except (OSError, RuntimeError) as exc:
        raise load_failed(f"VST2 plug-in not found: {module}", path=str(module)) from exc
    if resolved.suffix.lower() == ".vst" and (
        any(resolved.is_relative_to(Path(root).expanduser().resolve()) for root in _VST2_FOLDERS)
        or plugin_module_known(db, [str(module), str(resolved)])
    ):
        return
    raise AppError(
        error_code=ErrorCode.PLUGIN_LOAD_FAILED,
        message=f"Refusing to load {module}: not a .vst bundle in a VST folder or Live's database",
        hint="Install the plug-in in /Library/Audio/Plug-Ins/VST or ~/Library/Audio/Plug-Ins/VST "
        "and let Live scan it, then retry.",
        exit_code=ExitCode.EXECUTION_FAILED,
        details={"path": str(module)},
    )


def scan_plugin(identity: PluginIdentity, db: Path | None) -> list[PluginParameter]:
    require_macos()
    if identity.class_id is not None:
        module = vst3_module_path(db, identity.class_id)
        if module is None:
            raise load_failed(
                f"VST3 plug-in {identity.name!r} is not in Live's plug-in database",
                class_id=identity.class_id.hex(),
            )
        return scan_vst3(module, identity.class_id)
    if identity.module is not None and identity.unique_id is not None:
        require_loadable_vst2(identity.module, db)
        scanned = scan_vst2(identity.module, identity.unique_id, identity.state, bank=identity.bank)
        if identity.values is None:
            return scanned
        return [
            replace(parameter, value=identity.values[parameter.id])
            if parameter.id < len(identity.values)
            else parameter
            for parameter in scanned
        ]
    assert identity.component is not None
    return scan_au(*identity.component, identity.state)


def _slots(document: LiveSetDocument, device: ET.Element) -> list[ET.Element]:
    slots = [
        slot
        for slot in require(document, device, "ParameterList", where=device.tag)
        if slot.tag in (FLOAT_SLOT, ENUM_SLOT)
    ]
    for slot in slots:
        require_value(document, slot, "ParameterName", where=slot.tag)
        for tag in ("ParameterId", "VisualIndex"):
            _int_value(document, slot, tag, slot.tag)
    return slots


# _slots validated both values as integers.
def _slot_id(slot: ET.Element) -> int:
    return int(slot.find("ParameterId").get("Value"))  # type: ignore[union-attr, arg-type]


def _visual_index(slot: ET.Element) -> int:
    return int(slot.find("VisualIndex").get("Value"))  # type: ignore[union-attr, arg-type]


def _configured(slots: list[ET.Element]) -> list[ET.Element]:
    return sorted((slot for slot in slots if _slot_id(slot) != -1), key=_visual_index)


def _free(slots: list[ET.Element], kind: str) -> list[ET.Element]:
    return [slot for slot in slots if slot.tag == kind and _slot_id(slot) == -1]


def _slot_payload(slot: ET.Element, device_index: int) -> dict[str, Any]:
    parameter_id = _slot_id(slot)
    return {
        "id": parameter_id,
        "name": slot.find("ParameterName").get("Value"),  # type: ignore[union-attr]
        "kind": "enum" if slot.tag == ENUM_SLOT else "float",
        "visual_index": _visual_index(slot),
        "target": f"device.{device_index}.param.{parameter_id}",
    }


def _device_payload(device_index: int, identity: PluginIdentity) -> dict[str, Any]:
    return {"index": device_index, "format": identity.format, "name": identity.name}


def _free_counts(slots: list[ET.Element]) -> dict[str, int]:
    return {"float": len(_free(slots, FLOAT_SLOT)), "enum": len(_free(slots, ENUM_SLOT))}


def list_plugin_parameters(
    document: LiveSetDocument,
    scope: AutomationScope,
    device_index: int,
    *,
    available: bool,
    db: Path | None,
) -> dict[str, Any]:
    owner, scope_payload = _owner(document, scope)
    device = plugin_device(owner, device_index)
    identity = plugin_identity(document, device)
    slots = _slots(document, device)
    configured = [_slot_payload(slot, device_index) for slot in _configured(slots)]
    available_payload = None
    if available:
        used = {entry["id"] for entry in configured}
        available_payload = [
            {**parameter.to_dict(), "configured": parameter.id in used}
            for parameter in scan_plugin(identity, db)
        ]
    return {
        "path": str(document.path),
        "scope": scope_payload,
        "device": _device_payload(device_index, identity),
        "free_slots": _free_counts(slots),
        "configured": configured,
        "available": available_payload,
    }


def _resolve(selector: str, parameters: list[PluginParameter]) -> PluginParameter:
    if selector.isascii() and selector.isdigit():
        matches = [parameter for parameter in parameters if parameter.id == int(selector)]
    else:
        matches = [parameter for parameter in parameters if parameter.name == selector]
        if not matches:
            folded = selector.casefold()
            matches = [parameter for parameter in parameters if parameter.name.casefold() == folded]
    if len(matches) == 1:
        return matches[0]
    if not matches:
        raise _invalid(f"the plug-in has no automatable parameter {selector!r}", _PARAMS_HINT)
    raise _invalid(
        f"parameter name {selector!r} is ambiguous",
        _PARAMS_HINT,
        ids=[parameter.id for parameter in matches],
    )


def _fill(slot: ET.Element, parameter: PluginParameter, visual_index: int) -> None:
    slot.find("ParameterName").set("Value", parameter.name)  # type: ignore[union-attr]
    slot.find("ParameterId").set("Value", str(parameter.id))  # type: ignore[union-attr]
    slot.find("VisualIndex").set("Value", str(visual_index))  # type: ignore[union-attr]
    manual = slot.find("ParameterValue/Manual")
    if parameter.value is not None and manual is not None:
        enum = slot.tag == ENUM_SLOT
        manual.set("Value", str(int(parameter.value)) if enum else f"{parameter.value:.10g}")
    if slot.tag == ENUM_SLOT:
        count = slot.find("LastItemCount")
        if count is not None:
            count.set("Value", str(parameter.item_count))
        return
    for bound, value in (("First", "0"), ("Last", "1")):
        element = slot.find(f"LastUserRange/{bound}")
        if element is not None:
            element.set("Value", value)


def configure_plugin_parameters(
    document: LiveSetDocument,
    scope: AutomationScope,
    device_index: int,
    selectors: list[str],
    *,
    db: Path | None,
) -> dict[str, Any]:
    owner, scope_payload = _owner(document, scope)
    device = plugin_device(owner, device_index)
    identity = plugin_identity(document, device)
    slots = _slots(document, device)
    scanned = scan_plugin(identity, db)
    wanted: list[PluginParameter] = []
    for selector in selectors:
        parameter = _resolve(selector, scanned)
        if parameter not in wanted:
            wanted.append(parameter)
    configured = _configured(slots)
    used = {_slot_id(slot) for slot in configured}
    next_visual = 1 + max((_visual_index(slot) for slot in configured), default=-1)
    free = {kind: _free(slots, kind) for kind in (FLOAT_SLOT, ENUM_SLOT)}
    plan: list[tuple[ET.Element, PluginParameter]] = []
    for parameter in (parameter for parameter in wanted if parameter.id not in used):
        enum = identity.format == "au" and parameter.item_count is not None
        kind_free = free[ENUM_SLOT if enum else FLOAT_SLOT]
        if not kind_free:
            raise _invalid(
                f"no free {'enum' if enum else 'float'} parameter slot left for {parameter.name!r}",
                "Live keeps at most 128 configured parameters of each kind per device.",
            )
        plan.append((kind_free.pop(0), parameter))
    added: list[dict[str, Any]] = []
    for visual_index, (slot, parameter) in enumerate(plan, start=next_visual):
        _fill(slot, parameter, visual_index)
        added.append(_slot_payload(slot, device_index))
    return {
        "scope": scope_payload,
        "device": _device_payload(device_index, identity),
        "added": added,
        "already_configured": [p.to_dict() for p in wanted if p.id in used],
        "free_slots": _free_counts(slots),
    }


def _set_hex(element: ET.Element, data: bytes) -> None:
    """Write ``data`` as Live does: 80 hex digits per line, keeping the element's indentation."""
    text = element.text or ""
    body = text.strip()
    lead = text[: text.index(body)] if body else "\n"
    tail = text[len(text.rstrip()) :]
    hexed = data.hex().upper()
    element.text = lead + lead.join(hexed[i : i + 80] for i in range(0, len(hexed), 80)) + tail


def _preset_mismatch(message: str) -> AppError:
    return _invalid(message, "Pass a preset saved by the same plug-in and format as the device.")


def _au_preset_matches(identity: PluginIdentity, data: bytes) -> None:
    try:
        plist = plistlib.loads(data)
    except Exception as exc:  # plistlib raises several unrelated types
        raise _preset_mismatch("not an Audio Unit preset: the file is not a property list") from exc
    codes = tuple(
        plist.get(key) if isinstance(plist, dict) else None
        for key in ("type", "subtype", "manufacturer")
    )
    if codes != identity.component:
        raise _preset_mismatch(f"the preset belongs to another Audio Unit ({codes})")


def load_plugin_preset(
    document: LiveSetDocument,
    scope: AutomationScope,
    device_index: int,
    preset_path: Path,
    *,
    db: Path | None = None,
) -> dict[str, Any]:
    owner, scope_payload = _owner(document, scope)
    device = plugin_device(owner, device_index)
    identity = plugin_identity(document, device)
    configured = _configured(_slots(document, device))
    if not preset_path.is_file():
        raise _invalid(f"Preset file not found: {preset_path}", "Pass an existing preset file.")
    data = preset_path.read_bytes()
    info = require(document, device, "PluginDesc/*", where=device.tag)
    values: list[PluginParameter] = []
    #: (element, bytes) pairs written only after every check passed.
    writes: list[tuple[ET.Element, bytes]] = []
    vst2_params: ET.Element | None = None
    if identity.format == "vst3":
        preset = require(document, info, "Preset/Vst3Preset", where=info.tag)
        parsed = parse_vstpreset(data)
        if parsed.class_id != identity.class_id:
            raise _preset_mismatch("the preset belongs to another VST3 plug-in")
        writes = [
            (require(document, preset, "ProcessorState", where="Vst3Preset"), parsed.component),
            (
                require(document, preset, "ControllerState", where="Vst3Preset"),
                parsed.controller or b"",
            ),
        ]
    elif identity.format == "vst2":
        assert identity.module is not None and identity.unique_id is not None
        preset = require(document, info, "Preset/VstPreset", where=info.tag)
        parsed_fxp = parse_fxp(data)
        if parsed_fxp.unique_id != identity.unique_id:
            raise _preset_mismatch("the preset belongs to another VST2 plug-in")
        kind = _int_value(document, preset, "Type", "VstPreset")
        buffer = require(document, preset, "Buffer", where="VstPreset")
        export: Vst2Export = (
            "bank_chunk"
            if kind == _VST2_BANK_CHUNK
            else "program_chunk"
            if kind == _VST2_PROGRAM_CHUNK
            else "params"
        )
        require_loadable_vst2(identity.module, db)
        state, values = vst2_preset_state(
            identity.module, identity.unique_id, parsed_fxp, export=export
        )
        writes = [(buffer, state)]
        if export == "params":
            vst2_params = preset
    else:
        assert identity.component is not None
        preset = require(document, info, "Preset/AuPreset", where=info.tag)
        _au_preset_matches(identity, data)
        buffer = require(document, preset, "Buffer", where="AuPreset")
        state, values = au_preset_state(*identity.component, data)
        writes = [(buffer, state)]
    for element, payload in writes:
        _set_hex(element, payload)
    if vst2_params is not None:
        # The buffer now holds little-endian floats, one per parameter.
        for tag, value in (("ByteOrder", _VST2_LITTLE_ENDIAN), ("ParameterCount", len(values))):
            element = vst2_params.find(tag)
            if element is not None:
                element.set("Value", str(value))
    name = preset.find("Name")
    if name is not None:
        name.set("Value", preset_path.stem)
    updated = 0
    by_id = {parameter.id: parameter for parameter in values}
    for slot in configured:
        parameter = by_id.get(_slot_id(slot))
        manual = slot.find("ParameterValue/Manual")
        if parameter is None or parameter.value is None or manual is None:
            continue
        enum = slot.tag == ENUM_SLOT
        manual.set("Value", str(int(parameter.value)) if enum else f"{parameter.value:.10g}")
        updated += 1
    return {
        "scope": scope_payload,
        "device": _device_payload(device_index, identity),
        "preset": str(preset_path),
        "updated_parameters": updated,
    }
