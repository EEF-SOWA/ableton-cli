"""Tests for offline ``set clip replace-audio``."""

from __future__ import annotations

import json
import wave
from pathlib import Path

from ableton_cli.errors import ExitCode
from tests.liveset.live_set_builder import (
    SetSpec,
    TrackSpec,
    build_live_set_xml,
    read_live_set_xml,
    write_live_set,
)


def _audio_set(tmp_path: Path) -> Path:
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
