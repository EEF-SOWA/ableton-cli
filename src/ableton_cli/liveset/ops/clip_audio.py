"""Replace an audio clip's source file in a saved Live Set without losing warp, gain, or envelopes.

Live 12.4 does not expose ``Clip.replace_file`` over the Remote Script API, so deleting and
recreating a clip drops its warp markers, gain, and envelopes. Updating
``AudioClip/SampleRef/FileRef`` directly in the ``.als`` XML swaps the source audio file while
leaving every other clip setting intact.
"""

from __future__ import annotations

import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import require
from .automation import AutomationScope, _owner
from .follow_actions import _clip


def _invalid(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def _set_or_create_value(parent: ET.Element, tag: str, value: str) -> None:
    child = parent.find(tag)
    if child is None:
        child = ET.SubElement(parent, tag)
    child.set("Value", value)


def _relative_info(audio_path: Path, output_dir: Path) -> tuple[str, int]:
    try:
        rel = audio_path.relative_to(output_dir.resolve())
    except ValueError:
        return "", 0
    return rel.as_posix(), 3


def replace_clip_audio(
    document: LiveSetDocument,
    scope: AutomationScope,
    *,
    scene: int | None,
    start: float | None,
    audio_path: Path,
    output_path: Path,
) -> dict[str, Any]:
    """Swap an AudioClip's FileRef to ``audio_path`` while preserving warp, gain, and envelopes."""
    resolved_audio = audio_path.expanduser().resolve()
    if not resolved_audio.is_file():
        raise _invalid(
            f"audio_path does not exist or is not a file: {resolved_audio}",
            "Pass an existing audio file path to --audio-path.",
        )

    owner, scope_payload = _owner(document, scope)
    clip = _clip(document, owner, scene, start)
    if clip.tag != "AudioClip":
        raise _invalid(
            f"target clip is a {clip.tag}, not an AudioClip",
            "Select an audio clip on an audio track.",
        )

    sample_ref = require(document, clip, "SampleRef", where="AudioClip")
    file_ref = require(document, sample_ref, "FileRef", where="SampleRef")

    prev_path_el = file_ref.find("Path")
    prev_rel_el = file_ref.find("RelativePath")
    previous_path = (
        (prev_path_el.get("Value") if prev_path_el is not None else None)
        or (prev_rel_el.get("Value") if prev_rel_el is not None else None)
        or ""
    )

    relative_path, relative_path_type = _relative_info(resolved_audio, output_path.parent)
    _set_or_create_value(file_ref, "Path", str(resolved_audio))
    _set_or_create_value(file_ref, "RelativePath", relative_path)
    _set_or_create_value(file_ref, "RelativePathType", str(relative_path_type))

    size_el = file_ref.find("OriginalFileSize")
    if size_el is not None:
        size_el.set("Value", str(resolved_audio.stat().st_size))

    return {
        "scope": scope_payload,
        "scene": scene,
        "start": start,
        "clip": clip.tag,
        "previous_path": previous_path,
        "audio_path": str(resolved_audio),
        "relative_path": relative_path,
        "relative_path_type": relative_path_type,
    }
