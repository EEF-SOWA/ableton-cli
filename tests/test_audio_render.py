from __future__ import annotations

import json
import wave
from pathlib import Path

import pytest
from typer.testing import CliRunner

from ableton_cli.audio_synthesis import AudioSynthesisError, render_audio_spec
from ableton_cli.cli import app

runner = CliRunner()


def test_render_sine_sweep_and_noise_layers_deterministic(tmp_path: Path) -> None:
    spec = {
        "sample_rate": 22050,
        "duration_sec": 0.25,
        "normalize_peak": 0.9,
        "layers": [
            {"type": "sine_sweep", "freq": [160.0, 45.0], "decay": 0.2, "drive": 0.3, "gain": 0.9},
            {"type": "noise", "decay": 0.02, "lowpass_hz": 4000.0, "gain": 0.2},
        ],
    }
    out1 = tmp_path / "kick1.wav"
    out2 = tmp_path / "kick2.wav"

    res1 = render_audio_spec(spec, out_path=out1, seed=42)
    res2 = render_audio_spec(spec, out_path=out2, seed=42)

    assert res1["sha256"] == res2["sha256"]
    assert out1.read_bytes() == out2.read_bytes()
    assert res1["frames"] == int(22050 * 0.25)
    with wave.open(str(out1), "rb") as wav:
        assert wav.getnchannels() == 1
        assert wav.getframerate() == 22050
        assert wav.getnframes() == int(22050 * 0.25)


def test_render_rejects_unknown_oscillator_type(tmp_path: Path) -> None:
    with pytest.raises(AudioSynthesisError):
        render_audio_spec({"type": "quantum"}, out_path=tmp_path / "bad.wav")


def test_cli_audio_render_from_toml_spec(tmp_path: Path) -> None:
    spec_path = tmp_path / "snare.toml"
    spec_path.write_text(
        'type = "fm"\nfreq = 180.0\nmod_ratio = 1.5\nmod_index = 2.0\nduration_sec = 0.2\n',
        encoding="utf-8",
    )
    out_wav = tmp_path / "snare.wav"

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "audio",
            "render",
            "--spec",
            str(spec_path),
            "--out",
            str(out_wav),
            "--seed",
            "7",
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    assert payload["command"] == "audio render"
    assert out_wav.is_file()


@pytest.mark.parametrize(
    "spec",
    [
        {"sample_rate": "fast"},
        {"sample_rate": float("nan")},
        {"duration_sec": float("inf")},
        {"duration_sec": None},
        {"seed": []},
        {"freq": "a"},
        {"freq": [1, float("nan")]},
        {"layers": [{"gain": {}}]},
        {"lowpass_hz": "x"},
        {"normalize_peak": float("nan")},
        {"freq": 1e308, "mod_ratio": 1e308, "type": "fm"},
    ],
)
def test_render_reports_bad_numbers_as_spec_errors(tmp_path: Path, spec: dict) -> None:
    out = tmp_path / "a.wav"
    with pytest.raises(AudioSynthesisError):
        render_audio_spec({"duration_sec": 0.01, "sample_rate": 8000, **spec}, out_path=out)
    assert not out.exists()


def test_large_integer_seeds_stay_distinct(tmp_path: Path) -> None:
    spec = {"type": "noise", "duration_sec": 0.01, "sample_rate": 8000}
    first, second = (
        render_audio_spec({**spec, "seed": seed}, out_path=tmp_path / "a.wav")
        for seed in (2**53, 2**53 + 1)
    )
    assert (first["seed"], second["seed"]) == (2**53, 2**53 + 1)
    assert first["sha256"] != second["sha256"]


@pytest.mark.parametrize("seed", [True, None, "x", float("nan"), float("inf")])
def test_render_rejects_a_bad_seed(tmp_path: Path, seed: object) -> None:
    with pytest.raises(AudioSynthesisError, match="seed must be an integer"):
        render_audio_spec({"seed": seed}, out_path=tmp_path / "a.wav")


def test_a_spec_that_is_not_utf8_is_a_spec_error(tmp_path: Path) -> None:
    from ableton_cli.audio_synthesis import load_audio_spec

    path = tmp_path / "a.json"
    path.write_bytes('{"name": "é"}'.encode("latin-1"))
    with pytest.raises(AudioSynthesisError, match="could not be read"):
        load_audio_spec(path)
