"""Tests for offline ``set clip replace-audio``."""

from __future__ import annotations

import json
import struct
import wave
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

from ableton_cli.errors import ExitCode
from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.lint import lint_live_set
from ableton_cli.liveset.ops.clip_audio import _wav_frames_and_rate
from tests.liveset.live_set_builder import (
    SetSpec,
    TrackSpec,
    build_live_set_xml,
    read_live_set_xml,
    write_live_set,
)


def _audio_set(tmp_path: Path, *, project: bool = True) -> Path:
    if project:
        (tmp_path / "Ableton Project Info").mkdir(parents=True, exist_ok=True)
    spec = SetSpec(
        tracks=[
            TrackSpec(
                tag="AudioTrack",
                id=10,
                name="Vocal",
                session_clips=1,
                arrangement_clips=1,
            ),
            TrackSpec(tag="MidiTrack", id=11, name="Synth", session_clips=1),
        ]
    )
    return write_live_set(tmp_path / "Song.als", build_live_set_xml(spec))


def _write_wav(path: Path, frames: int = 4410, rate: int = 44100) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as handle:
        handle.setnchannels(2)
        handle.setsampwidth(3)
        handle.setframerate(rate)
        handle.writeframes(b"\x00" * 6 * frames)
    return path


def test_replace_audio_session_clip_preserves_warp_markers_and_sets_relative_path(
    runner, cli_app, tmp_path: Path
) -> None:
    src = _audio_set(tmp_path)
    out = tmp_path / "Song-replaced.als"
    new_wav = _write_wav(tmp_path / "Samples" / "Vocal-v2.wav")

    res = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-name",
            "Vocal",
            "--scene",
            "0",
            "--audio-path",
            str(new_wav),
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    assert payload["result"]["relative_path"] == "Samples/Vocal-v2.wav"
    assert payload["result"]["relative_path_type"] == 3
    assert payload["result"]["audio_path"] == str(new_wav.resolve())

    root = read_live_set_xml(out)
    clip = root.find(".//AudioTrack//ClipSlotList/ClipSlot/ClipSlot/Value/AudioClip")
    assert clip is not None
    assert clip.find("SampleRef/FileRef/Path").get("Value") == str(new_wav.resolve())
    assert clip.find("SampleRef/FileRef/RelativePath").get("Value") == "Samples/Vocal-v2.wav"
    assert clip.find("SampleRef/FileRef/OriginalFileSize").get("Value") == str(
        new_wav.stat().st_size
    )
    assert clip.find("SampleRef/FileRef/OriginalCrc").get("Value") == "0"
    assert clip.find("SampleRef/DefaultDuration").get("Value") == "4410"
    assert clip.find("SampleRef/DefaultSampleRate").get("Value") == "44100"
    assert clip.find("SampleRef/LastModDate").get("Value") == str(int(new_wav.stat().st_mtime))
    # Warp markers stay intact.
    assert len(clip.findall("WarpMarkers/WarpMarker")) == 2


@pytest.mark.parametrize(("warped", "expected_end"), [("true", 0.2), ("false", 0.1)])
def test_replace_audio_clamps_end_markers(runner, cli_app, tmp_path, warped, expected_end):
    src = _audio_set(tmp_path)
    root = read_live_set_xml(src)
    clip = root.find(".//AudioClip")
    ET.SubElement(clip, "IsWarped", Value=warped)
    loop = ET.SubElement(clip, "Loop")
    ET.SubElement(loop, "LoopStart", Value="0")
    ET.SubElement(loop, "LoopEnd", Value="2")
    ET.SubElement(loop, "HiddenLoopStart", Value="0")
    ET.SubElement(loop, "HiddenLoopEnd", Value="2")
    ET.SubElement(loop, "OutMarker", Value="4")
    write_live_set(src, root)
    audio = _write_wav(tmp_path / "short.wav")
    out = tmp_path / "replaced.als"
    result = runner.invoke(
        cli_app,
        [
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(audio),
            "--clamp-markers",
        ],
    )
    assert result.exit_code == 0, result.output
    clip = read_live_set_xml(out).find(".//AudioClip")
    assert float(clip.find("Loop/LoopEnd").attrib["Value"]) == pytest.approx(expected_end)
    assert float(clip.find("Loop/HiddenLoopEnd").attrib["Value"]) == pytest.approx(expected_end)
    assert float(clip.find("Loop/OutMarker").attrib["Value"]) == pytest.approx(0.2)
    assert len(clip.findall("WarpMarkers/WarpMarker")) == 2


def test_replace_audio_clamp_markers_uses_matching_warp_segment(runner, cli_app, tmp_path: Path):
    src = _audio_set(tmp_path)
    root = read_live_set_xml(src)
    clip = root.find(".//AudioClip")
    ET.SubElement(clip, "IsWarped", Value="true")
    markers = clip.find("WarpMarkers")
    markers.clear()
    ET.SubElement(markers, "WarpMarker", Id="0", SecTime="0", BeatTime="0")
    ET.SubElement(markers, "WarpMarker", Id="1", SecTime="1", BeatTime="2")
    ET.SubElement(markers, "WarpMarker", Id="2", SecTime="3", BeatTime="10")
    loop = ET.SubElement(clip, "Loop")
    ET.SubElement(loop, "LoopStart", Value="0")
    ET.SubElement(loop, "LoopEnd", Value="12")
    ET.SubElement(loop, "OutMarker", Value="12")
    write_live_set(src, root)
    audio = _write_wav(tmp_path / "two_sec.wav", frames=88200, rate=44100)
    out = tmp_path / "replaced.als"

    result = runner.invoke(
        cli_app,
        [
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(audio),
            "--clamp-markers",
        ],
    )
    assert result.exit_code == 0, result.output
    clip = read_live_set_xml(out).find(".//AudioClip")
    assert float(clip.find("Loop/LoopEnd").attrib["Value"]) == pytest.approx(6.0)
    assert float(clip.find("Loop/OutMarker").attrib["Value"]) == pytest.approx(6.0)


@pytest.mark.parametrize(
    "case",
    ["loop_start_after_end", "too_few_markers", "non_monotonic_markers"],
)
def test_replace_audio_clamp_markers_rejects_invalid_timing(
    runner, cli_app, tmp_path: Path, case: str
) -> None:
    src = _audio_set(tmp_path)
    root = read_live_set_xml(src)
    clip = root.find(".//AudioClip")
    ET.SubElement(clip, "IsWarped", Value="true")
    loop = ET.SubElement(clip, "Loop")
    ET.SubElement(loop, "LoopStart", Value="1" if case == "loop_start_after_end" else "0")
    ET.SubElement(loop, "LoopEnd", Value="2")
    if case == "too_few_markers":
        markers = clip.find("WarpMarkers")
        markers.remove(markers.findall("WarpMarker")[1])
    elif case == "non_monotonic_markers":
        clip.find("WarpMarkers").findall("WarpMarker")[1].set("SecTime", "0")
    write_live_set(src, root)
    audio = _write_wav(tmp_path / "short.wav")
    out = tmp_path / "should_not_exist.als"

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(audio),
            "--clamp-markers",
        ],
    )
    assert result.exit_code == ExitCode.INVALID_ARGUMENT.value, result.stdout
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"
    assert not out.exists()


def test_replace_audio_arrangement_clip_external_path(runner, cli_app, tmp_path: Path) -> None:
    proj = tmp_path / "proj"
    proj.mkdir()
    src = _audio_set(proj)
    out = proj / "Song-replaced.als"
    external_wav = _write_wav(tmp_path / "outside.wav")

    res = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--start",
            "0",
            "--audio-path",
            str(external_wav),
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["result"]["relative_path"] == ""
    assert payload["result"]["relative_path_type"] == 0


def test_replace_audio_rejects_midi_clip_missing_file_and_read_only(
    runner, cli_app, tmp_path: Path
) -> None:
    src = _audio_set(tmp_path)
    out = tmp_path / "Song-out.als"
    wav = _write_wav(tmp_path / "take.wav")
    not_wav = tmp_path / "take.mp3"
    not_wav.write_bytes(b"ID3")

    midi_res = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-name",
            "Synth",
            "--scene",
            "0",
            "--audio-path",
            str(wav),
        ],
    )
    assert midi_res.exit_code == ExitCode.INVALID_ARGUMENT.value
    assert json.loads(midi_res.stdout)["error"]["code"] == "INVALID_ARGUMENT"

    missing_res = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(tmp_path / "nope.wav"),
        ],
    )
    assert missing_res.exit_code == ExitCode.INVALID_ARGUMENT.value

    not_wav_res = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(not_wav),
        ],
    )
    assert not_wav_res.exit_code == ExitCode.INVALID_ARGUMENT.value
    assert "not a readable WAV" in json.loads(not_wav_res.stdout)["error"]["message"]
    assert not out.exists()

    ro_res = runner.invoke(
        cli_app,
        [
            "--read-only",
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(wav),
        ],
    )
    assert ro_res.exit_code == ExitCode.EXECUTION_FAILED.value
    assert json.loads(ro_res.stdout)["error"]["code"] == "READ_ONLY_VIOLATION"


def _pack_wav(fmt_body: bytes, data_size: int, *, junk: bytes = b"") -> bytes:
    chunks = b"fmt " + struct.pack("<I", len(fmt_body)) + fmt_body
    if junk:
        chunks += b"JUNK" + struct.pack("<I", len(junk)) + junk + (b"\x00" * (len(junk) % 2))
    chunks += b"data" + struct.pack("<I", data_size) + (b"\x00" * data_size)
    return b"RIFF" + struct.pack("<I", 4 + len(chunks)) + b"WAVE" + chunks


def test_wav_parser_accepts_float_extensible_and_odd_chunks(tmp_path: Path) -> None:
    float_fmt = struct.pack("<HHIIHH", 3, 2, 48000, 48000 * 8, 8, 32)
    float_wav = tmp_path / "float.wav"
    float_wav.write_bytes(_pack_wav(float_fmt, data_size=800, junk=b"hello"))
    assert _wav_frames_and_rate(float_wav) == (100, 48000)

    ext_fmt = struct.pack("<HHIIHHHHIH", 0xFFFE, 2, 96000, 96000 * 8, 8, 32, 22, 32, 3, 3) + (
        b"\x00" * 14
    )
    ext_wav = tmp_path / "extensible.wav"
    ext_wav.write_bytes(_pack_wav(ext_fmt, data_size=1600))
    assert _wav_frames_and_rate(ext_wav) == (200, 96000)


@pytest.mark.parametrize(
    "payload",
    [
        # Truncated fmt chunk (stops before sample rate / block align).
        b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00",
        b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x02\x00\x44\xac\x00\x00",
        # Truncated WAVE_FORMAT_EXTENSIBLE fmt chunk.
        b"RIFF\x30\x00\x00\x00WAVEfmt \x28\x00\x00\x00\xfe\xff" + b"\x00" * 16,
        # Compressed IMA ADPCM WAV (format tag 0x0011).
        _pack_wav(struct.pack("<HHIIHH", 0x0011, 1, 44100, 22050, 256, 4), data_size=2560),
        # WAVE_FORMAT_EXTENSIBLE with a compressed SubFormat tag (0x0002).
        _pack_wav(
            struct.pack("<HHIIHHHHIH", 0xFFFE, 1, 44100, 22050, 256, 4, 22, 4, 1, 2) + b"\x00" * 14,
            data_size=2560,
        ),
    ],
)
def test_replace_audio_rejects_truncated_and_compressed_wavs(
    runner, cli_app, tmp_path: Path, payload: bytes
) -> None:
    src = _audio_set(tmp_path)
    out = tmp_path / "Song-out.als"
    bad_wav = tmp_path / "bad.wav"
    bad_wav.write_bytes(payload)

    res = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(bad_wav),
        ],
    )
    assert res.exit_code == ExitCode.INVALID_ARGUMENT.value, res.stdout
    assert json.loads(res.stdout)["error"]["code"] == "INVALID_ARGUMENT"
    assert not out.exists()


def test_replace_audio_resolves_relative_path_against_project_root(
    runner, cli_app, tmp_path: Path
) -> None:
    proj = tmp_path / "Song Project"
    src = _audio_set(proj)
    # Create the arrangement clip's existing sample so lint only reflects the replaced session clip.
    _write_wav(proj / "Samples" / "Clip0.wav")
    edits = proj / "Edits"
    edits.mkdir()

    # Sample inside a subfolder resolves relative to the project root, passing set lint cleanly.
    sub_wav = _write_wav(edits / "Take.wav")
    out_sub = edits / "Song-sub.als"
    res_sub = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out_sub),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(sub_wav),
        ],
    )
    assert res_sub.exit_code == 0, res_sub.stdout
    payload_sub = json.loads(res_sub.stdout)["result"]
    assert payload_sub["relative_path"] == "Edits/Take.wav"
    assert payload_sub["relative_path_type"] == 3
    assert lint_live_set(load_live_set(out_sub))["findings"] == []

    # Sample in project Samples/ stays project-relative even when --out lives in a subfolder.
    proj_wav = _write_wav(proj / "Samples" / "Vocal.wav")
    out_proj = edits / "Song-proj.als"
    res_proj = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(src),
            "--out",
            str(out_proj),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(proj_wav),
        ],
    )
    assert res_proj.exit_code == 0, res_proj.stdout
    payload_proj = json.loads(res_proj.stdout)["result"]
    assert payload_proj["relative_path"] == "Samples/Vocal.wav"
    assert payload_proj["relative_path_type"] == 3
    assert lint_live_set(load_live_set(out_proj))["findings"] == []

    # Outside any Ableton Project Info folder, RelativePathType falls back to 0 (absolute path).
    loose = tmp_path / "loose"
    loose_src = _audio_set(loose, project=False)
    loose_wav = _write_wav(loose / "Samples" / "Vocal.wav")
    loose_out = loose / "Song-loose.als"
    res_loose = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "clip",
            "replace-audio",
            "--path",
            str(loose_src),
            "--out",
            str(loose_out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--audio-path",
            str(loose_wav),
        ],
    )
    assert res_loose.exit_code == 0, res_loose.stdout
    payload_loose = json.loads(res_loose.stdout)["result"]
    assert payload_loose["relative_path"] == ""
    assert payload_loose["relative_path_type"] == 0
