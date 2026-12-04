from __future__ import annotations

import json
from pathlib import Path

import pytest
from live_set_builder import SetSpec


@pytest.mark.parametrize("raw_time", ["Infinity", "NaN"])
def test_set_locators_replace_rejects_non_finite_time(
    runner, cli_app, live_set_factory, tmp_path: Path, raw_time: str
) -> None:
    src = live_set_factory(SetSpec(locators=[(0.0, "Old")]))
    before = src.read_bytes()
    out = tmp_path / "locators.als"

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "locators",
            "replace",
            "--path",
            str(src),
            "--out",
            str(out),
            "--locators-json",
            f'[{{"time":{raw_time},"name":"Drop"}}]',
        ],
    )

    assert result.exit_code == 2, result.stdout
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"
    assert src.read_bytes() == before
    assert not out.exists()


@pytest.mark.parametrize(
    "anchor_args",
    [("--anchor-beat", "nan"), ("--anchor-to", "nan"), ("--anchor-beat", "inf")],
)
def test_set_tempo_set_rejects_non_finite_anchor(
    runner, cli_app, live_set_factory, tmp_path: Path, anchor_args: tuple[str, str]
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0, locators=[(8.0, "Verse")]))
    before = path.read_bytes()
    out = tmp_path / "Retempo.als"

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "tempo",
            "set",
            "--path",
            str(path),
            "--out",
            str(out),
            "--bpm",
            "90",
            "--keep-seconds",
            *anchor_args,
        ],
    )

    assert result.exit_code == 2, result.stdout
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"
    assert path.read_bytes() == before
    assert not out.exists()
