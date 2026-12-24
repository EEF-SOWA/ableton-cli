from __future__ import annotations

import json
from pathlib import Path

import pytest
from live_set_builder import SetSpec, TrackSpec
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.errors import AppError
from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.inspect import inspect_live_set
from ableton_cli.liveset.lint import lint_live_set
from ableton_cli.liveset.ops.groups import create_group
from ableton_cli.liveset.save import save_live_set

runner = CliRunner()


def test_set_locators_replace_writes_sorted_locators_and_passes_lint(
    live_set_factory, tmp_path: Path
) -> None:
    src = live_set_factory(SetSpec(locators=[(0.0, "Old")]))
    out = tmp_path / "locators.als"

    res = runner.invoke(
        app,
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
            '[{"time":32.0,"name":"Drop"},{"time":0.0,"name":"Intro"}]',
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    assert payload["result"]["locator_count"] == 2
    assert payload["result"]["replaced_count"] == 1

    doc = load_live_set(out)
    assert lint_live_set(doc)["error_count"] == 0
    inspected = inspect_live_set(doc)
    assert [(loc["time"], loc["name"]) for loc in inspected["locators"]] == [
        (0.0, "Intro"),
        (32.0, "Drop"),
    ]


def test_set_automation_shape_writes_curve_points_and_passes_lint(
    live_set_factory, tmp_path: Path
) -> None:
    src = live_set_factory(SetSpec())
    out = tmp_path / "auto_shape.als"

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "set",
            "automation",
            "shape",
            "--path",
            str(src),
            "--out",
            str(out),
            "--main",
            "--target",
            "mixer.tempo",
            "--shape",
            "scurve",
            "--from",
            "120",
            "--to",
            "132",
            "--start",
            "0",
            "--length",
            "32",
            "--resolution",
            "5",
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["result"]["point_count"] == 5
    doc = load_live_set(out)
    assert lint_live_set(doc)["error_count"] == 0
    inspected = inspect_live_set(doc)
    assert inspected["song"]["tempo"] == 120.0
    assert inspected["song"]["tempo_automated"] is True


def test_set_group_create_inserts_group_track_and_assigns_children(
    live_set_factory, tmp_path: Path
) -> None:
    src = live_set_factory(
        SetSpec(
            tracks=[
                TrackSpec(tag="MidiTrack", id=10, name="Kick"),
                TrackSpec(tag="AudioTrack", id=11, name="Snare"),
                TrackSpec(tag="MidiTrack", id=12, name="Lead"),
            ]
        )
    )
    out = tmp_path / "grouped.als"

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "set",
            "group",
            "create",
            "--path",
            str(src),
            "--out",
            str(out),
            "--name",
            "Drums",
            "--track-index",
            "0",
            "--track-index",
            "1",
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    group_id = payload["result"]["group_id"]

    doc = load_live_set(out)
    assert lint_live_set(doc)["error_count"] == 0
    tracks = inspect_live_set(doc)["tracks"]
    assert [(t["type"], t["name"], t["group_id"]) for t in tracks] == [
        ("group", "Drums", None),
        ("midi", "Kick", group_id),
        ("audio", "Snare", group_id),
        ("midi", "Lead", None),
    ]
    gt = doc.live_set.find("./Tracks/GroupTrack")
    assert gt is not None
    assert gt.find("./DeviceChain/AudioOutputRouting") is not None
    assert gt.find("./DeviceChain/FreezeSequencer") is not None
    assert gt.find("./DeviceChain/Mixer/Speaker") is not None
    assert gt.find("./TrackDelay") is not None


def test_group_create_needs_adjacent_tracks_in_any_order(live_set_factory) -> None:  # noqa: ANN001
    path = live_set_factory(
        SetSpec(tracks=[TrackSpec("MidiTrack", 10 + i, name) for i, name in enumerate("ABC")])
    )
    with pytest.raises(AppError, match="next to each other") as exc:
        create_group(load_live_set(path), track_indices=[0, 2], name="G")
    assert exc.value.error_code == "INVALID_ARGUMENT"
    grouped = create_group(load_live_set(path), track_indices=[2, 1, 2], name="G")
    assert len(grouped["member_tracks"]) == 2


def test_saved_set_has_the_umask_permissions_and_leaves_no_partial_file(
    live_set_factory,  # noqa: ANN001
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    document = load_live_set(live_set_factory(SetSpec()))
    out = tmp_path / "out" / "new.als"
    out.parent.mkdir()
    plain = tmp_path / "plain"
    plain.touch()
    synced: list[int] = []
    monkeypatch.setattr("ableton_cli.liveset.atomic_file.os.fsync", synced.append)
    save_live_set(document, out)
    assert out.stat().st_mode == plain.stat().st_mode
    assert len(synced) == 1
    load_live_set(out)

    def full(*_args: object) -> None:
        raise OSError("disk full")

    monkeypatch.setattr("ableton_cli.liveset.atomic_file.os.replace", full)
    with pytest.raises(OSError, match="disk full"):
        save_live_set(document, out.with_name("other.als"))
    assert list(out.parent.iterdir()) == [out]
