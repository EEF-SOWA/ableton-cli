from __future__ import annotations

from pathlib import Path

import pytest
from live_set_builder import SetSpec

from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.inspect import inspect_live_set
from ableton_cli.liveset.ops.tempo import MAX_BPM, MIN_BPM, write_tempo


def test_write_tempo_updates_the_manual_value(tmp_path: Path, live_set_factory) -> None:  # noqa: ANN001
    path = live_set_factory(SetSpec(tempo=120.0))

    summary = write_tempo(load_live_set(path), 128.0)

    assert summary == {"tempo": 128.0, "previous_tempo": 120.0, "tempo_automated": False}
    assert _manual_value_after_write(path, tmp_path, 128.0) == "128"


def test_write_tempo_formats_fractional_tempos_without_trailing_zeros(
    tmp_path: Path,
    live_set_factory,  # noqa: ANN001
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))

    assert _manual_value_after_write(path, tmp_path, 128.5) == "128.5"


def test_write_tempo_reads_back_through_set_inspect(tmp_path: Path, live_set_factory) -> None:  # noqa: ANN001
    from ableton_cli.liveset.save import save_live_set

    path = live_set_factory(SetSpec(tempo=120.0))
    document = load_live_set(path)
    write_tempo(document, 96.0)
    out = tmp_path / "retempo.als"
    save_live_set(document, out)

    inspected = inspect_live_set(load_live_set(out))

    assert inspected["song"]["tempo"] == 96.0
    assert inspected["song"]["tempo_automated"] is False


def test_write_tempo_reports_the_effective_value_of_an_envelope_default(
    live_set_factory,  # noqa: ANN001
) -> None:
    path = live_set_factory(
        SetSpec(tempo=120.0, tempo_envelope=[("-63072000", "132")]),
    )

    summary = write_tempo(load_live_set(path), 128.0)

    assert summary["previous_tempo"] == 132.0


def test_write_tempo_refuses_an_automated_tempo(live_set_factory) -> None:  # noqa: ANN001
    path = live_set_factory(
        SetSpec(tempo=120.0, tempo_envelope=[("-63072000", "120"), ("0", "128")]),
    )

    with pytest.raises(Exception) as excinfo:
        write_tempo(load_live_set(path), 100.0)

    error = excinfo.value
    assert error.error_code == "INVALID_ARGUMENT"  # type: ignore[attr-defined]
    assert "automated" in error.message  # type: ignore[attr-defined]


@pytest.mark.parametrize("bpm", [MIN_BPM - 1, MAX_BPM + 1, 0.0, -120.0])
def test_write_tempo_rejects_tempos_outside_lives_range(
    live_set_factory,  # noqa: ANN001
    bpm: float,
) -> None:
    path = live_set_factory(SetSpec(tempo=120.0))

    with pytest.raises(Exception) as excinfo:
        write_tempo(load_live_set(path), bpm)

    assert excinfo.value.error_code == "INVALID_ARGUMENT"  # type: ignore[attr-defined]


def test_write_tempo_accepts_the_range_bounds(live_set_factory) -> None:  # noqa: ANN001
    path = live_set_factory(SetSpec(tempo=120.0))
    document = load_live_set(path)

    assert write_tempo(document, MIN_BPM)["tempo"] == MIN_BPM
    assert write_tempo(document, MAX_BPM)["tempo"] == MAX_BPM


def _manual_value_after_write(path: Path, tmp_path: Path, bpm: float) -> str:
    from ableton_cli.liveset.save import save_live_set

    document = load_live_set(path)
    write_tempo(document, bpm)
    out = tmp_path / f"tempo-{bpm:g}.als"
    save_live_set(document, out)
    return _manual_value(out)


def _manual_value(path: Path) -> str:
    document = load_live_set(path)
    tempo = document.live_set.find("MainTrack/DeviceChain/Mixer/Tempo")
    assert tempo is not None
    manual = tempo.find("Manual")
    assert manual is not None
    return str(manual.get("Value"))
