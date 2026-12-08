"""Replace an audio clip's source file in a saved Live Set without losing warp, gain, or envelopes.

Live 12.4 does not expose ``Clip.replace_file`` over the Remote Script API, so deleting and
recreating a clip drops its warp markers, gain, and envelopes. Updating
``AudioClip/SampleRef/FileRef`` directly in the ``.als`` XML swaps the source audio file while
leaving every other clip setting intact. The SampleRef's length, rate, and date fields are
rewritten from the new WAV header so Live does not keep the old file's metadata.
"""

from __future__ import annotations

import struct
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..media import find_project_root
from ..model import require
from .automation import AutomationScope, _owner
from .follow_actions import _clip

_UNCOMPRESSED_WAV_FORMATS = (1, 3)  # PCM, IEEE float
_WAVE_FORMAT_EXTENSIBLE = 0xFFFE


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


def _relative_info(audio_path: Path, output_path: Path) -> tuple[str, int]:
    project_root = find_project_root(output_path)
    if project_root is None:
        return "", 0
    try:
        rel = audio_path.relative_to(project_root)
    except ValueError:
        return "", 0
    return rel.as_posix(), 3


def _is_uncompressed_fmt(header: bytes, offset: int, size: int) -> bool:
    if size < 14 or offset + 22 > len(header):
        return False
    audio_format = struct.unpack_from("<H", header, offset + 8)[0]
    if audio_format in _UNCOMPRESSED_WAV_FORMATS:
        return True
    return (
        audio_format == _WAVE_FORMAT_EXTENSIBLE
        and size >= 40
        and offset + 48 <= len(header)
        and struct.unpack_from("<H", header, offset + 32)[0] in _UNCOMPRESSED_WAV_FORMATS
    )


def _wav_frames_and_rate(path: Path) -> tuple[int, int]:
    """Frame count and sample rate from a RIFF/WAVE header (PCM, float, and extensible)."""
    not_wav = _invalid(
        f"audio_path is not a readable WAV file: {path}",
        "Convert the replacement audio to WAV; its header gives Live the sample length.",
    )
    # shortcut: reads 1 MiB, so a WAV with more metadata before its data chunk is rejected.
    with path.open("rb") as handle:
        header = handle.read(1 << 20)
    if header[:4] != b"RIFF" or header[8:12] != b"WAVE":
        raise not_wav
    rate = block_align = 0
    offset = 12
    while offset + 8 <= len(header):
        chunk_id = header[offset : offset + 4]
        size = struct.unpack_from("<I", header, offset + 4)[0]
        if chunk_id == b"fmt " and not _is_uncompressed_fmt(header, offset, size):
            raise not_wav
        if chunk_id == b"fmt ":
            rate = struct.unpack_from("<I", header, offset + 12)[0]
            block_align = struct.unpack_from("<H", header, offset + 20)[0]
        elif chunk_id == b"data" and rate and block_align:
            return size // block_align, rate
        offset += 8 + size + size % 2
    raise not_wav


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
    frames, sample_rate = _wav_frames_and_rate(resolved_audio)

    prev_path_el = file_ref.find("Path")
    prev_rel_el = file_ref.find("RelativePath")
    previous_path = (
        (prev_path_el.get("Value") if prev_path_el is not None else None)
        or (prev_rel_el.get("Value") if prev_rel_el is not None else None)
        or ""
    )

    relative_path, relative_path_type = _relative_info(resolved_audio, output_path)
    _set_or_create_value(file_ref, "Path", str(resolved_audio))
    _set_or_create_value(file_ref, "RelativePath", relative_path)
    _set_or_create_value(file_ref, "RelativePathType", str(relative_path_type))

    stat = resolved_audio.stat()
    for parent, tag, value in (
        (file_ref, "OriginalFileSize", stat.st_size),
        # Live writes 0 when it has not computed a file's CRC.
        (file_ref, "OriginalCrc", 0),
        (sample_ref, "LastModDate", int(stat.st_mtime)),
        (sample_ref, "DefaultDuration", frames),
        (sample_ref, "DefaultSampleRate", sample_rate),
    ):
        element = parent.find(tag)
        if element is not None:
            element.set("Value", str(value))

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
