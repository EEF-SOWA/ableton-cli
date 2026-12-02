from __future__ import annotations

import json
from pathlib import Path

import pytest
from live_set_builder import SetSpec, read_live_set_xml


def _invoke(runner, cli_app, *args: str, global_args: tuple[str, ...] = ()):  # noqa: ANN001
    result = runner.invoke(
        cli_app, ["--output", "json", *global_args, "set", "tempo", "set", *args]
    )
    return result, json.loads(result.stdout)


def test_set_tempo_set_writes_a_new_set(runner, cli_app, live_set_factory, tmp_path: Path) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))
    before = path.read_bytes()
    out = tmp_path / "Retempo.als"

    result, payload = _invoke(
        runner, cli_app, "--path", str(path), "--out", str(out), "--bpm", "128"
    )

    assert result.exit_code == 0, result.stdout
    assert payload["command"] == "set tempo set"
    assert payload["result"] == {
        "path": str(path),
        "out": str(out),
        "tempo": 128.0,
        "previous_tempo": 120.0,
        "tempo_automated": False,
    }
    assert path.read_bytes() == before
    tempo = read_live_set_xml(out).find("LiveSet/MainTrack/DeviceChain/Mixer/Tempo/Manual")
    assert tempo is not None
    assert tempo.get("Value") == "128"


def test_set_tempo_set_output_passes_lint(
    runner, cli_app, live_set_factory, tmp_path: Path
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))
    out = tmp_path / "Retempo.als"
    _invoke(runner, cli_app, "--path", str(path), "--out", str(out), "--bpm", "90")

    result = runner.invoke(cli_app, ["--output", "json", "set", "lint", "--path", str(out)])

    assert result.exit_code == 0, result.stdout


def test_set_tempo_set_rejects_an_automated_tempo(
    runner, cli_app, live_set_factory, tmp_path: Path
) -> None:
    path = live_set_factory(
        SetSpec(tempo=120.0, tempo_envelope=[("-63072000", "120"), ("0", "128")]),
    )
    out = tmp_path / "Retempo.als"

    result, payload = _invoke(
        runner, cli_app, "--path", str(path), "--out", str(out), "--bpm", "90"
    )

    assert result.exit_code == 2, result.stdout
    assert payload["error"]["code"] == "INVALID_ARGUMENT"
    assert "automated" in payload["error"]["message"]
    assert not out.exists()


@pytest.mark.parametrize("bpm", ["10", "1000"])
def test_set_tempo_set_rejects_out_of_range_tempos(
    runner, cli_app, live_set_factory, tmp_path: Path, bpm: str
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))
    out = tmp_path / "Retempo.als"

    result, payload = _invoke(runner, cli_app, "--path", str(path), "--out", str(out), "--bpm", bpm)

    assert result.exit_code == 2, result.stdout
    assert payload["error"]["code"] == "INVALID_ARGUMENT"
    assert not out.exists()


def test_set_tempo_set_refuses_to_overwrite(runner, cli_app, live_set_factory) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))
    existing = live_set_factory(SetSpec(tempo=120.0), name="Existing.als")

    result, payload = _invoke(
        runner, cli_app, "--path", str(path), "--out", str(existing), "--bpm", "128"
    )

    assert result.exit_code == 2, result.stdout
    assert payload["error"]["code"] == "INVALID_ARGUMENT"


def test_set_tempo_set_is_blocked_by_read_only(
    runner, cli_app, live_set_factory, tmp_path: Path
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))
    out = tmp_path / "Retempo.als"

    result, payload = _invoke(
        runner,
        cli_app,
        "--path",
        str(path),
        "--out",
        str(out),
        "--bpm",
        "128",
        global_args=("--read-only",),
    )

    assert result.exit_code == 20, result.stdout
    assert payload["error"]["code"] == "READ_ONLY_VIOLATION"
    assert not out.exists()


def test_set_tempo_set_keep_seconds_reports_moved_clips(
    runner, cli_app, live_set_factory, tmp_path: Path
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0, locators=[(8.0, "Verse")]))
    out = tmp_path / "Retempo.als"

    result, payload = _invoke(
        runner, cli_app, "--path", str(path), "--out", str(out), "--bpm", "90", "--keep-seconds"
    )

    assert result.exit_code == 0, result.stdout
    assert payload["result"]["moved_locators"] == 1
    assert payload["result"]["anchor_beat"] == 0.0
    assert payload["result"]["anchor_to"] == 0.0
    locator = read_live_set_xml(out).find("LiveSet/Locators/Locators/Locator/Time")
    assert locator is not None
    assert locator.get("Value") == "6"


def test_set_tempo_set_rejects_anchors_without_keep_seconds(
    runner, cli_app, live_set_factory, tmp_path: Path
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))
    out = tmp_path / "Retempo.als"

    result, payload = _invoke(
        runner, cli_app, "--path", str(path), "--out", str(out), "--bpm", "90", "--anchor-beat", "4"
    )

    assert result.exit_code == 2, result.stdout
    assert payload["error"]["code"] == "INVALID_ARGUMENT"
    assert not out.exists()
