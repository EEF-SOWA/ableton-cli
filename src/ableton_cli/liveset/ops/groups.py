"""Create a GroupTrack in a Live Set and assign existing regular tracks to it."""

from __future__ import annotations

import xml.etree.ElementTree as ET
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..ids import global_id_elements
from ..model import parse_number, require, require_value, track_name
from .automation import REGULAR_TRACK_TAGS


def _invalid(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def _allocate_ids(document: LiveSetDocument) -> list[int]:
    used = [
        parse_number(document, el.get("Id", ""), element=f"{el.tag}@Id", kind=int)
        for el in global_id_elements(document.root)
    ]
    current_next = int(require_value(document, document.live_set, "NextPointeeId", where=""))
    start = max(current_next, (max(used) + 1) if used else 0)
    return [start]


def _add_param(
    parent: ET.Element,
    tag: str,
    value: str,
    next_id: list[int],
    bounds: tuple[str, str],
    *,
    mod_tag: str = "ModulationTarget",
) -> None:
    param = ET.SubElement(parent, tag)
    ET.SubElement(param, "Manual", Value=value)
    rng = ET.SubElement(param, "MidiControllerRange")
    ET.SubElement(rng, "Min", Value=bounds[0])
    ET.SubElement(rng, "Max", Value=bounds[1])
    ET.SubElement(param, "AutomationTarget", Id=str(next_id[0]))
    next_id[0] += 1
    ET.SubElement(param, mod_tag, Id=str(next_id[0]))
    next_id[0] += 1


def _build_group_track(
    *,
    track_id: int,
    name: str,
    color: int,
    send_count: int,
    next_id: list[int],
) -> ET.Element:
    group = ET.Element("GroupTrack", Id=str(track_id))
    name_el = ET.SubElement(group, "Name")
    ET.SubElement(name_el, "EffectiveName", Value=name)
    ET.SubElement(name_el, "UserName", Value=name)
    ET.SubElement(group, "Color", Value=str(color))
    ET.SubElement(ET.SubElement(group, "AutomationEnvelopes"), "Envelopes")
    ET.SubElement(group, "TrackGroupId", Value="-1")
    chain = ET.SubElement(group, "DeviceChain")
    mixer = ET.SubElement(chain, "Mixer")
    sends = ET.SubElement(mixer, "Sends")
    for idx in range(send_count):
        holder = ET.SubElement(sends, "TrackSendHolder", Id=str(idx))
        _add_param(holder, "Send", "0.0003162277571", next_id, ("0.0003162277571", "1"))
    _add_param(mixer, "Pan", "0", next_id, ("-1", "1"))
    _add_param(
        mixer,
        "Volume",
        "1",
        next_id,
        ("0.0003162277571", "1.99526238"),
        mod_tag="VolumeModulationTarget",
    )
    ET.SubElement(ET.SubElement(chain, "DeviceChain"), "Devices")
    return group


def _validate_group_targets(
    document: LiveSetDocument, regular: list[ET.Element], indices: list[int]
) -> None:
    for idx in indices:
        if not (0 <= idx < len(regular)):
            raise _invalid(
                f"track index out of range: {idx}",
                f"Use indices in 0..{len(regular) - 1}.",
            )
        gid = int(require_value(document, regular[idx], "TrackGroupId", where=regular[idx].tag))
        if gid >= 0:
            raise _invalid(
                f"track {idx} is already inside group {gid}",
                "Select ungrouped tracks.",
            )


def _assign_group_id(
    document: LiveSetDocument, regular: list[ET.Element], indices: list[int], group_id: int
) -> list[str]:
    for idx in indices:
        require(document, regular[idx], "TrackGroupId", where=regular[idx].tag).set(
            "Value", str(group_id)
        )
    return [track_name(document, regular[idx]) for idx in indices]


def create_group(
    document: LiveSetDocument,
    *,
    track_indices: list[int],
    name: str,
    color: int = 0,
) -> dict[str, Any]:
    cleaned_name = name.strip()
    if not cleaned_name:
        raise _invalid("group name must not be empty", "Pass a non-empty --name.")
    if not track_indices:
        raise _invalid("at least one --track-index is required", "Pass --track-index.")
    unique_indices = list(dict.fromkeys(track_indices))
    tracks_el = require(document, document.live_set, "Tracks", where="")
    all_tracks = list(tracks_el)
    regular = [tr for tr in all_tracks if tr.tag in REGULAR_TRACK_TAGS]
    _validate_group_targets(document, regular, unique_indices)
    group_id = max((int(tr.get("Id", "0")) for tr in all_tracks), default=0) + 1
    next_id = _allocate_ids(document)
    _insert_group_track(
        document,
        tracks_el=tracks_el,
        all_tracks=all_tracks,
        regular=regular,
        unique_indices=unique_indices,
        group_id=group_id,
        name=cleaned_name,
        color=color,
        next_id=next_id,
    )
    members = _assign_group_id(document, regular, unique_indices, group_id)
    require(document, document.live_set, "NextPointeeId", where="").set("Value", str(next_id[0]))
    return {"group_id": group_id, "name": cleaned_name, "member_tracks": members}


def _insert_group_track(
    document: LiveSetDocument,
    *,
    tracks_el: Any,
    all_tracks: list[Any],
    regular: list[Any],
    unique_indices: list[int],
    group_id: int,
    name: str,
    color: int,
    next_id: Any,
) -> None:
    group_el = _build_group_track(
        track_id=group_id,
        name=name,
        color=color,
        send_count=sum(1 for tr in all_tracks if tr.tag == "ReturnTrack"),
        next_id=next_id,
    )
    tracks_el.insert(all_tracks.index(regular[min(unique_indices)]), group_el)
