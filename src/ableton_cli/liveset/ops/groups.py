"""Create a GroupTrack in a Live Set and assign existing regular tracks to it."""

from __future__ import annotations

import copy
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..ids import global_id_elements
from ..model import parse_number, require, require_value, track_name
from .automation import REGULAR_TRACK_TAGS

_GROUP_TEMPLATE_PATH = Path(__file__).with_name("group_track_template.xml")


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


def _resize_indexed_children(parent: ET.Element | None, count: int) -> None:
    if parent is None:
        return
    children = list(parent)
    if not children:
        return
    template = copy.deepcopy(children[0])
    parent.clear()
    for idx in range(count):
        item = copy.deepcopy(template)
        item.set("Id", str(idx))
        parent.append(item)


def _build_group_track(
    *,
    track_id: int,
    name: str,
    color: int,
    send_count: int,
    scene_count: int,
    next_id: list[int],
) -> ET.Element:
    group = ET.fromstring(_GROUP_TEMPLATE_PATH.read_text(encoding="utf-8"))
    group.set("Id", str(track_id))
    for tag in ("EffectiveName", "UserName"):
        el = group.find(f"./Name/{tag}")
        if el is not None:
            el.set("Value", name)
    color_el = group.find("./Color")
    if color_el is not None:
        color_el.set("Value", str(color))
    tgid_el = group.find("./TrackGroupId")
    if tgid_el is not None:
        tgid_el.set("Value", "-1")

    _resize_indexed_children(group.find("./DeviceChain/Mixer/Sends"), send_count)
    slot_count = max(scene_count, 1)
    _resize_indexed_children(group.find("./Slots"), slot_count)
    _resize_indexed_children(group.find("./DeviceChain/FreezeSequencer/ClipSlotList"), slot_count)

    for el in global_id_elements(group):
        el.set("Id", str(next_id[0]))
        next_id[0] += 1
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
    if indices != list(range(indices[0], indices[-1] + 1)):
        raise _invalid(
            f"tracks to group must be next to each other, got {indices}",
            "Live groups only adjacent tracks. Pass consecutive --track-index values.",
        )


def _assign_group_id(
    document: LiveSetDocument, regular: list[ET.Element], indices: list[int], group_id: int
) -> list[str]:
    for idx in indices:
        tr = regular[idx]
        require(document, tr, "TrackGroupId", where=tr.tag).set("Value", str(group_id))
        aor = tr.find("./DeviceChain/AudioOutputRouting")
        if aor is not None:
            for tag, val in (
                ("Target", "AudioOut/GroupTrack"),
                ("UpperDisplayString", "Group"),
                ("LowerDisplayString", ""),
            ):
                el = aor.find(tag)
                if el is not None:
                    el.set("Value", val)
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
    unique_indices = sorted(set(track_indices))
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
    scenes_el = document.live_set.find("Scenes")
    scene_count = sum(1 for c in scenes_el if c.tag == "Scene") if scenes_el is not None else 0
    group_el = _build_group_track(
        track_id=group_id,
        name=name,
        color=color,
        send_count=sum(1 for tr in all_tracks if tr.tag == "ReturnTrack"),
        scene_count=scene_count,
        next_id=next_id,
    )
    tracks_el.insert(all_tracks.index(regular[min(unique_indices)]), group_el)
