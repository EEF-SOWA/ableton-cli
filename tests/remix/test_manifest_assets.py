from __future__ import annotations

import json
from pathlib import Path

import pytest

from ableton_cli.errors import AppError
from ableton_cli.remix.analyze import analyze_audio, import_beatgrid, import_sections
from ableton_cli.remix.arranger import generate_plan, planned_steps
from ableton_cli.remix.generators import generate_chords, generate_drums
from ableton_cli.remix.manifest import (
    init_manifest,
    load_manifest,
    save_manifest,
    set_target,
)
from ableton_cli.remix.vocal_chop import build_vocal_chop


def test_remix_manifest_init_and_asset_registry_normalize_paths(tmp_path: Path) -> None:
    from ableton_cli.remix.assets import add_asset, list_assets
    from ableton_cli.remix.manifest import init_manifest, load_manifest

    source = tmp_path / "song.wav"
    vocal = tmp_path / "vocal.wav"
    source.write_bytes(b"source")
    vocal.write_bytes(b"vocal")

    manifest_path = init_manifest(
        source_audio_path=source,
        project=tmp_path / "proj",
        rights_status="private_test",
    )
    manifest = load_manifest(manifest_path)

    assert manifest["schema_version"] == 2
    assert manifest["source_audio_path"] == str(source.resolve())
    assert manifest["rights_status"] == "private_test"
    assert manifest["sections"] == []
    assert manifest["stems"] == []

    added = add_asset(manifest_path, role="vocal", path=vocal)
    assert added["path"] == str(vocal.resolve())
    assert added["role"] == "vocal"

    reloaded = load_manifest(manifest_path)
    assert list_assets(reloaded) == [added]


def test_section_import_and_plan_generate_stable_batch_steps(tmp_path: Path) -> None:
    from ableton_cli.remix.analyze import import_sections
    from ableton_cli.remix.arranger import generate_plan, planned_steps
    from ableton_cli.remix.assets import add_asset
    from ableton_cli.remix.manifest import init_manifest, load_manifest

    source = tmp_path / "song.wav"
    vocal = tmp_path / "vocal.wav"
    inst = tmp_path / "instrumental.wav"
    for path in (source, vocal, inst):
        path.write_bytes(b"audio")

    manifest_path = init_manifest(source_audio_path=source, project=tmp_path / "proj")
    add_asset(manifest_path, role="vocal", path=vocal)
    add_asset(manifest_path, role="instrumental", path=inst)
    import_sections(manifest_path, "intro:1-8,verse:9-24,pre:25-32,chorus:33-48")

    plan = generate_plan(manifest_path, style="anime-club")

    assert plan["style"] == "anime-club"
    assert plan["sections"][0]["name"] == "intro"
    assert plan["steps"][0]["name"] == "arrangement_clip_create"
    assert plan["steps"][0]["args"]["track"] == 2
    assert plan["steps"][0]["args"]["audio_path"] == str(inst.resolve())

    stored = planned_steps(load_manifest(manifest_path))
    assert stored["step_count"] == len(plan["steps"])
    assert stored["steps"] == plan["steps"]


def _project(tmp_path: Path) -> Path:
    from ableton_cli.remix.assets import add_asset
    from ableton_cli.remix.manifest import init_manifest

    source = tmp_path / "song.wav"
    source.write_bytes(b"audio")
    manifest_path = init_manifest(source_audio_path=source, project=tmp_path / "proj")
    add_asset(manifest_path, role="vocal", path=source)
    return manifest_path


def _edit(manifest_path: Path, **fields: object) -> None:
    payload = json.loads(manifest_path.read_text(encoding="utf-8"))
    manifest_path.write_text(json.dumps({**payload, **fields}), encoding="utf-8")


def test_init_refuses_to_overwrite_a_manifest(tmp_path: Path) -> None:
    manifest_path = _project(tmp_path)
    before = manifest_path.read_bytes()
    with pytest.raises(AppError, match="already exists") as exc:
        init_manifest(source_audio_path=tmp_path / "b.wav", project=manifest_path)
    assert exc.value.error_code == "INVALID_ARGUMENT"
    assert manifest_path.read_bytes() == before


def test_a_failed_manifest_write_keeps_the_old_file(tmp_path: Path, monkeypatch) -> None:  # noqa: ANN001
    manifest_path = _project(tmp_path)
    before = manifest_path.read_bytes()

    def full(*_args: object) -> None:
        raise OSError("disk full")

    monkeypatch.setattr("ableton_cli.liveset.atomic_file.os.replace", full)
    with pytest.raises(OSError, match="disk full"):
        save_manifest(manifest_path, {"schema_version": 2})
    assert manifest_path.read_bytes() == before
    assert list(manifest_path.parent.iterdir()) == [manifest_path]


@pytest.mark.parametrize("steps", [[{"name": "tracks_delete", "args": {"track": 0}}], [5], "x"])
def test_apply_runs_only_arrangement_clip_steps(tmp_path: Path, steps: object) -> None:
    manifest_path = _project(tmp_path)
    _edit(manifest_path, arrangement_plan={"steps": steps})
    with pytest.raises(AppError) as exc:
        planned_steps(load_manifest(manifest_path))
    assert exc.value.error_code == "INVALID_ARGUMENT"


def test_plan_warns_about_the_default_track_and_rejects_a_bad_ref(tmp_path: Path) -> None:
    manifest_path = _project(tmp_path)
    plan = generate_plan(manifest_path, style="anime-club")
    assert plan["steps"][0]["args"]["track"] == 2
    assert [w["code"] for w in plan["warnings"]] == ["default_target_track"]

    _edit(manifest_path, ableton_track_refs={"vocal": 5})
    plan = generate_plan(manifest_path, style="anime-club")
    assert plan["steps"][0]["args"]["track"] == 5
    assert plan["warnings"] == []

    _edit(manifest_path, ableton_track_refs={"vocal": "Lead"})
    with pytest.raises(AppError, match="no valid track index"):
        generate_plan(manifest_path, style="anime-club")


def test_vocal_chop_rejects_an_unknown_target_track(tmp_path: Path) -> None:
    manifest_path = _project(tmp_path)
    import_sections(manifest_path, "chorus:1-8")
    options = {"source": "vocal", "section": "chorus", "slice_grid": "1/8", "create_trigger": False}
    with pytest.raises(AppError, match="no track index for 'chops'"):
        build_vocal_chop(manifest_path, target_track="chops", **options)
    _edit(manifest_path, ableton_track_refs={"chops": 4})
    result = build_vocal_chop(manifest_path, target_track="chops", **options)
    assert result["args"]["target_track"] == 4


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), 0.0, -1.0])
def test_bad_tempos_and_bar_counts_are_rejected(tmp_path: Path, bad: float) -> None:
    manifest_path = _project(tmp_path)
    calls = (
        lambda: analyze_audio(manifest_path, detect="", manual_bpm=bad, manual_key=None),
        lambda: set_target(manifest_path, bpm=bad, key=None),
        lambda: generate_chords(manifest_path, progression="i", key="C minor", bars_per_chord=bad),
    )
    for call in calls:
        with pytest.raises(AppError) as exc:
            call()
        assert exc.value.error_code == "INVALID_ARGUMENT"
    with pytest.raises(AppError, match="finite"):
        import_beatgrid(manifest_path, "0.0,nan")


def test_a_section_without_valid_bars_is_an_invalid_argument(tmp_path: Path) -> None:
    manifest_path = _project(tmp_path)
    _edit(manifest_path, sections=[{"name": "chorus", "start_bar": "x"}])
    with pytest.raises(AppError, match="no valid start_bar"):
        generate_drums(manifest_path, style="four-on-the-floor", section="chorus")


def test_reading_a_v1_manifest_does_not_write_it(tmp_path: Path, runner, cli_app) -> None:  # noqa: ANN001
    manifest_path = _project(tmp_path)
    _edit(manifest_path, schema_version=1)
    before = manifest_path.read_bytes()

    result = runner.invoke(
        cli_app,
        [
            "--read-only",
            "--output",
            "json",
            "audio",
            "asset",
            "list",
            "--project",
            str(manifest_path),
        ],
    )
    assert result.exit_code == 0, result.stdout
    assert load_manifest(manifest_path)["schema_version"] == 2
    assert manifest_path.read_bytes() == before

    set_target(manifest_path, bpm=120.0, key=None)
    assert json.loads(manifest_path.read_text(encoding="utf-8"))["schema_version"] == 2


def test_a_manifest_that_is_not_utf8_is_an_invalid_argument(tmp_path: Path) -> None:
    manifest_path = _project(tmp_path)
    manifest_path.write_bytes('{"rights_status": "é"}'.encode("latin-1"))
    with pytest.raises(AppError, match="not valid JSON") as exc:
        load_manifest(manifest_path)
    assert exc.value.error_code == "INVALID_ARGUMENT"


def test_apply_surfaces_the_plan_warnings(tmp_path: Path, runner, cli_app) -> None:  # noqa: ANN001
    manifest_path = _project(tmp_path)
    generate_plan(manifest_path, style="anime-club")
    result = runner.invoke(
        cli_app,
        ["--output", "json", "remix", "apply", "--dry-run", "--project", str(manifest_path)],
    )
    assert result.exit_code == 0, result.stdout
    warnings = json.loads(result.stdout)["result"]["warnings"]
    assert [w["code"] for w in warnings] == ["default_target_track"]
