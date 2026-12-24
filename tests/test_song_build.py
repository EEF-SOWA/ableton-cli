from __future__ import annotations

import json
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.client.ableton_client import AbletonClient
from ableton_cli.errors import AppError, ErrorCode, ExitCode
from ableton_cli.song_build import SongBuildError, compile_song_build_plan
from remote_script.AbletonCliRemote.command_backend import dispatch_command

runner = CliRunner()


def _note(pitch: int, start: float) -> dict[str, Any]:
    return {"pitch": pitch, "start_time": start, "duration": 1.0, "velocity": 100, "mute": False}


def _compile(
    spec: dict[str, Any],
    *,
    scale: dict[str, Any] | None = None,
    occupied: dict[int, frozenset[int]] | None = None,
    reader: Callable[[int, int], dict[str, Any] | None] | None = None,
) -> dict[str, Any]:
    return compile_song_build_plan(
        spec,
        song_info={"tempo": 120.0},
        tracks_payload={"tracks": [{"index": 0, "name": "Bass", "kind": "midi", "devices": []}]},
        scenes_payload={"scenes": [{"index": 0, "name": "Intro"}]},
        scale_payload=scale,
        occupied_clips=occupied,
        clip_notes_reader=reader,
    )


def test_compile_song_build_plan_is_idempotent_when_session_matches() -> None:
    spec = {
        "tempo": 124.0,
        "tracks": [{"name": "Drums", "type": "midi"}],
        "scenes": ["Intro", "Drop"],
    }
    song_info = {"tempo": 124.0}
    tracks = {"tracks": [{"index": 0, "name": "Drums", "kind": "midi", "devices": []}]}
    scenes = {"scenes": [{"index": 0, "name": "Intro"}, {"index": 1, "name": "Drop"}]}

    plan = compile_song_build_plan(
        spec, song_info=song_info, tracks_payload=tracks, scenes_payload=scenes
    )
    assert plan["in_sync"] is True
    assert plan["steps"] == []


def test_compile_song_build_plan_emits_steps_for_missing_entities_and_clips() -> None:
    spec = {
        "tempo": 128.0,
        "tracks": [{"name": "Drums", "type": "midi"}, {"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {
            "Drums/Intro": {"length": 4.0, "pattern": "36 ~ 38 ~"},
        },
    }
    plan = compile_song_build_plan(
        spec,
        song_info={"tempo": 120.0},
        tracks_payload={"tracks": []},
        scenes_payload={"scenes": []},
    )
    assert plan["in_sync"] is False
    names = [step["name"] for step in plan["steps"]]
    assert names == [
        "set_tempo",
        "create_midi_track",
        "set_track_name",
        "create_midi_track",
        "set_track_name",
        "create_scene",
        "set_scene_name",
        "create_clip",
        "replace_clip_notes",
    ]


class _SongBuildClientStub:
    def __init__(self) -> None:
        self.batches: list[list[dict[str, Any]]] = []
        self.scale: dict[str, Any] = {"root_note": 0, "scale_name": None, "scale_mode": None}

    def session_snapshot(self) -> dict[str, Any]:
        return {
            "song_info": {"tempo": 120.0},
            "tracks_list": {"tracks": []},
            "scenes_list": {"scenes": []},
            "tracks_detail": [],
        }

    def song_scale_get(self) -> dict[str, Any]:
        return self.scale

    def clip_props_get(self, track: int, clip: int) -> dict[str, Any]:
        raise AssertionError(f"unexpected props read for track {track} clip {clip}")

    def get_clip_notes(
        self,
        track: int,
        clip: int,
        start_time: float | None,
        end_time: float | None,
        pitch: int | None,
    ) -> dict[str, Any]:
        raise AssertionError(f"unexpected note read for track {track} clip {clip}")

    def execute_batch(self, steps: list[dict[str, Any]]) -> dict[str, Any]:
        self.batches.append(steps)
        return {"step_count": len(steps), "completed_steps": len(steps)}


def test_compile_song_build_plan_skips_matching_scale_and_clip_notes() -> None:
    spec = {
        "tempo": 120.0,
        "key": {"root": "F#", "name": "Minor", "mode": True},
        "tracks": [{"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {"Bass/Intro": {"length": 4.0, "notes": [_note(36, 0.0), _note(38, 2.0)]}},
    }
    plan = _compile(
        spec,
        scale={"root_note": 6, "scale_name": "Minor", "scale_mode": True},
        occupied={0: frozenset({0})},
        reader=lambda _track, _clip: {
            "length": 4.0,
            "notes": [
                {**_note(36, 0.0), "note_id": 1, "probability": 1.0, "release_velocity": 64},
                {**_note(38, 2.0), "note_id": 2, "probability": 1.0, "release_velocity": 64},
            ],
        },
    )
    assert plan["in_sync"] is True
    assert plan["steps"] == []


def test_compile_song_build_plan_replaces_notes_when_the_slot_differs() -> None:
    spec = {
        "tracks": [{"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {"Bass/Intro": {"length": 4.0, "notes": [_note(36, 0.0)]}},
    }
    plan = _compile(
        spec,
        occupied={0: frozenset({0})},
        reader=lambda _track, _clip: {"length": 4.0, "notes": [_note(40, 0.0)]},
    )
    assert [step["name"] for step in plan["steps"]] == ["replace_clip_notes"]
    assert plan["steps"][0]["label"] == "repopulate clip Bass/Intro"


def test_compile_song_build_plan_resizes_an_existing_clip_with_a_different_length() -> None:
    spec = {
        "tracks": [{"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {"Bass/Intro": {"length": 8.0, "notes": [_note(36, 0.0)]}},
    }
    plan = _compile(
        spec,
        occupied={0: frozenset({0})},
        reader=lambda _track, _clip: {"length": 4.0, "notes": [_note(36, 0.0)]},
    )
    assert [step["name"] for step in plan["steps"]] == ["clip_loop_set", "replace_clip_notes"]
    assert plan["steps"][0]["args"] == {
        "track": 0,
        "clip": 0,
        "start": 0.0,
        "end": 8.0,
        "enabled": True,
    }


def test_compile_song_build_plan_rejects_an_unreadable_clip_in_the_target_slot() -> None:
    spec = {
        "tracks": [{"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {"Bass/Intro": {"length": 4.0, "notes": [_note(36, 0.0)]}},
    }
    with pytest.raises(SongBuildError, match="non-MIDI clip"):
        _compile(spec, occupied={0: frozenset({0})}, reader=lambda _track, _clip: None)


def test_compile_song_build_plan_rejects_notes_beyond_the_clip_length() -> None:
    spec = {
        "tracks": [{"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {"Bass/Intro": {"length": 4.0, "notes": [_note(36, 0.0), _note(36, 8.0)]}},
    }
    with pytest.raises(SongBuildError, match="outside its length"):
        _compile(spec)


def test_song_build_client_stub_matches_real_client_surface() -> None:
    for name in (
        "session_snapshot",
        "song_scale_get",
        "clip_props_get",
        "get_clip_notes",
        "execute_batch",
    ):
        assert hasattr(AbletonClient, name), f"stub method {name} is missing on AbletonClient"


class _PermissiveRemoteBackend:
    """Accepts every remote call so handler argument validation is the only gate."""

    def __init__(self) -> None:
        self.calls: list[str] = []

    def resolve_track_ref(self, track_ref: dict[str, Any]) -> int:
        self.calls.append("resolve_track_ref")
        return int(track_ref["index"])

    def __getattr__(self, name: str) -> Any:
        def _call(*_args: Any, **_kwargs: Any) -> dict[str, Any]:
            self.calls.append(name)
            return {"step": name}

        return _call


def test_song_build_steps_satisfy_remote_handler_contract() -> None:
    spec = {
        "tempo": 128.0,
        "key": {"root": "F#", "name": "Minor", "mode": True},
        "tracks": [
            {"name": "Bass", "type": "midi", "instrument": "Operator"},
            {"name": "Pad", "type": "midi"},
        ],
        "scenes": ["Intro", "Drop"],
        "clips": {
            "Bass/Intro": {"length": 4.0, "pattern": "c2 ~ c2*2 eb2"},
            "Pad/Drop": {"length": 16.0, "progression": "Am F C G"},
        },
    }
    plan = compile_song_build_plan(
        spec,
        song_info={"tempo": 120.0},
        tracks_payload={"tracks": []},
        scenes_payload={"scenes": []},
    )
    backend = _PermissiveRemoteBackend()
    for step in plan["steps"]:
        dispatch_command(backend, step["name"], step["args"])
    assert "set_track_name" in backend.calls
    assert "create_clip" in backend.calls
    assert "replace_clip_notes" in backend.calls


def test_cli_song_build_plan_and_apply(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    client = _SongBuildClientStub()
    monkeypatch.setattr("ableton_cli.commands.song.get_client", lambda _ctx: client)

    spec_path = tmp_path / "song.json"
    spec_path.write_text(
        json.dumps(
            {
                "tempo": 130.0,
                "tracks": [{"name": "Lead", "type": "midi"}],
                "scenes": ["Main"],
                "clips": {"Lead/Main": {"length": 4.0, "pattern": "c3 e3 g3 c4"}},
            }
        ),
        encoding="utf-8",
    )

    plan_res = runner.invoke(
        app,
        ["--output", "json", "song", "build", str(spec_path), "--plan"],
    )
    assert plan_res.exit_code == 0, plan_res.stdout
    plan_payload = json.loads(plan_res.stdout)
    assert plan_payload["result"]["applied"] is False
    assert len(client.batches) == 0

    apply_res = runner.invoke(
        app,
        ["--output", "json", "song", "build", str(spec_path)],
    )
    assert apply_res.exit_code == 0, apply_res.stdout
    apply_payload = json.loads(apply_res.stdout)
    assert apply_payload["result"]["applied"] is True
    assert len(client.batches) == 1


def test_cli_song_build_does_not_reload_an_instrument_on_a_track_with_devices(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    client = _SongBuildClientStub()
    # The remote tracks_list rows have no devices key; devices come from tracks_detail.
    client.session_snapshot = lambda: {  # type: ignore[method-assign]
        "song_info": {"tempo": 120.0},
        "tracks_list": {"tracks": [{"index": 0, "name": "Bass"}]},
        "scenes_list": {"scenes": []},
        "tracks_detail": [{"index": 0, "clips": [], "devices": [{"index": 0, "name": "Operator"}]}],
    }
    monkeypatch.setattr("ableton_cli.commands.song.get_client", lambda _ctx: client)
    spec_path = tmp_path / "song.json"
    spec_path.write_text(
        json.dumps({"tracks": [{"name": "Bass", "type": "midi", "instrument": "Operator"}]}),
        encoding="utf-8",
    )

    res = runner.invoke(app, ["--output", "json", "song", "build", str(spec_path), "--plan"])
    assert res.exit_code == 0, res.stdout
    assert json.loads(res.stdout)["result"]["steps"] == []


_OCCUPIED_SPEC_BASE = {"tracks": [{"name": "Bass", "type": "midi"}], "scenes": ["Intro"]}


def _occupied_plan(clip_spec: dict[str, Any], existing: dict[str, Any]) -> dict[str, Any]:
    return _compile(
        {**_OCCUPIED_SPEC_BASE, "clips": {"Bass/Intro": clip_spec}},
        occupied={0: frozenset({0})},
        reader=lambda _track, _clip: existing,
    )


def test_compile_song_build_plan_keeps_notes_when_the_spec_clip_defines_none() -> None:
    plan = _occupied_plan({"length": 4.0}, {"length": 4.0, "notes": [_note(36, 0.0)]})
    assert plan["in_sync"] is True
    resized = _occupied_plan({"length": 8.0}, {"length": 4.0, "notes": [_note(36, 0.0)]})
    assert [step["name"] for step in resized["steps"]] == ["clip_loop_set"]


def test_compile_song_build_plan_clears_notes_for_an_explicit_empty_list() -> None:
    plan = _occupied_plan({"length": 4.0, "notes": []}, {"length": 4.0, "notes": [_note(36, 0.0)]})
    assert [step["name"] for step in plan["steps"]] == ["replace_clip_notes"]
    assert plan["steps"][0]["args"]["notes"] == []


def test_compile_song_build_plan_resets_a_loop_that_does_not_start_at_zero() -> None:
    plan = _occupied_plan(
        {"length": 4.0, "notes": [_note(36, 0.0)]},
        {"length": 4.0, "loop_start": 4.0, "notes": [_note(36, 0.0)]},
    )
    assert plan["in_sync"] is False
    assert [step["name"] for step in plan["steps"]] == ["clip_loop_set"]
    assert plan["steps"][0]["args"]["start"] == 0.0
    assert plan["steps"][0]["args"]["end"] == 4.0


def test_compile_song_build_plan_rejects_a_duplicate_existing_track_name() -> None:
    with pytest.raises(SongBuildError, match="'Bass' matches more than one existing track"):
        compile_song_build_plan(
            {"tracks": [{"name": "Bass"}]},
            song_info={"tempo": 120.0},
            tracks_payload={"tracks": [{"index": 0, "name": "Bass"}, {"index": 1, "name": "Bass"}]},
            scenes_payload={"scenes": []},
        )


def test_compile_song_build_plan_rejects_a_note_without_start_time() -> None:
    spec = {
        **_OCCUPIED_SPEC_BASE,
        "clips": {"Bass/Intro": {"notes": [{"pitch": 36, "duration": 1.0}]}},
    }
    with pytest.raises(SongBuildError, match=r"'Bass/Intro' notes\[0\] missing start_time"):
        _compile(spec)


_CHANCE_PATTERN = " ".join(["c3?"] * 16)


@pytest.mark.parametrize(
    ("track", "scene", "starts"),
    [
        ("Bass", "Intro", [0.25, 0.5, 0.75, 1.5, 1.75, 2.25, 3.75]),
        ("Bäss", "Ïntro", [0.25, 1.25, 1.5, 2.0, 2.5, 2.75, 3.5]),
    ],
)
def test_compile_song_build_plan_seeds_chance_patterns_from_the_clip_key(
    track: str, scene: str, starts: list[float]
) -> None:
    # The same literals pin the Rust port (rust/app/src/song_build.rs) to identical notes.
    spec = {
        "tracks": [{"name": track}],
        "scenes": [scene],
        "clips": {f"{track}/{scene}": {"length": 4.0, "pattern": _CHANCE_PATTERN}},
    }
    for _ in range(2):
        plan = compile_song_build_plan(
            spec,
            song_info={},
            tracks_payload={"tracks": []},
            scenes_payload={"scenes": []},
        )
        notes = plan["steps"][-1]["args"]["notes"]
        assert [note["start_time"] for note in notes] == starts


def _occupied_client(props: dict[str, Any] | AppError) -> _SongBuildClientStub:
    client = _SongBuildClientStub()
    client.session_snapshot = lambda: {  # type: ignore[method-assign]
        "song_info": {"tempo": 120.0},
        "tracks_list": {"tracks": [{"index": 0, "name": "Bass"}]},
        "scenes_list": {"scenes": [{"index": 0, "name": "Intro"}]},
        "tracks_detail": [{"index": 0, "clips": [{"index": 0}], "devices": []}],
    }

    def _props(_track: int, _clip: int) -> dict[str, Any]:
        if isinstance(props, AppError):
            raise props
        return props

    client.clip_props_get = _props  # type: ignore[method-assign]
    return client


def _write_occupied_spec(tmp_path: Path) -> Path:
    spec_path = tmp_path / "song.json"
    spec_path.write_text(
        json.dumps({"clips": {"Bass/Intro": {"length": 4.0, "notes": [_note(36, 0.0)]}}}),
        encoding="utf-8",
    )
    return spec_path


def test_cli_song_build_propagates_a_clip_read_timeout(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    timeout = AppError(
        error_code=ErrorCode.TIMEOUT, message="timed out", exit_code=ExitCode.TIMEOUT
    )
    client = _occupied_client(timeout)
    monkeypatch.setattr("ableton_cli.commands.song.get_client", lambda _ctx: client)
    spec_path = _write_occupied_spec(tmp_path)

    res = runner.invoke(app, ["--output", "json", "song", "build", str(spec_path), "--plan"])
    assert res.exit_code == int(ExitCode.TIMEOUT), res.stdout
    assert json.loads(res.stdout)["error"]["code"] == "TIMEOUT"


def test_cli_song_build_reports_non_midi_only_when_props_say_so(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    client = _occupied_client({"length": 4.0, "loop_start": 0.0, "is_midi_clip": False})
    monkeypatch.setattr("ableton_cli.commands.song.get_client", lambda _ctx: client)
    spec_path = _write_occupied_spec(tmp_path)

    res = runner.invoke(app, ["--output", "json", "song", "build", str(spec_path), "--plan"])
    assert res.exit_code == int(ExitCode.INVALID_ARGUMENT), res.stdout
    assert "non-MIDI clip" in json.loads(res.stdout)["error"]["message"]


def test_compile_song_build_plan_defaults_mute_on_spec_notes() -> None:
    # The remote rejects notes without mute, which a hand-written spec usually leaves out.
    spec = {
        "tracks": [{"name": "Bass", "type": "midi"}],
        "scenes": ["Intro"],
        "clips": {
            "Bass/Intro": {
                "length": 4.0,
                "notes": [{"pitch": 36, "start_time": 0.0, "duration": 0.5, "velocity": 100}],
            }
        },
    }
    plan = _compile(spec)
    (step,) = [s for s in plan["steps"] if s["name"] == "replace_clip_notes"]
    assert step["args"]["notes"][0]["mute"] is False


_NOTE = {"pitch": 60, "start_time": 0.0, "duration": 1.0}


@pytest.mark.parametrize(
    "spec",
    [
        {"tempo": "fast"},
        {"tempo": float("nan")},
        {"tempo": 0},
        {"tracks": 5},
        {"tracks": ["Bass"]},
        {"scenes": "Intro"},
        {"clips": {"Bass/Intro": 5}},
        {"clips": {"Bass/Intro": {"length": "x"}}},
        {"clips": {"Bass/Intro": {"length": float("inf")}}},
        {"clips": {"Bass/Intro": {"length": 0}}},
        {"clips": {"Bass/Intro": {"notes": 5}}},
        {"clips": {"Bass/Intro": {"notes": [5]}}},
        {"clips": {"Bass/Intro": {"notes": [{**_NOTE, "start_time": None}]}}},
        {"clips": {"Bass/Intro": {"notes": [{"start_time": 0.0}]}}},
        {"clips": {"Bass/Intro": {"notes": [{**_NOTE, "duration": float("nan")}]}}},
        {"clips": {"Bass/Intro": {"pattern": "c4", "velocity": []}}},
        {"clips": {"Bass/Intro": {"progression": "i", "key": "C minor", "bars_per_chord": "x"}}},
        {"clips": {"Bass/Intro": {"progression": "i", "key": "C minor", "rhythm": 5}}},
    ],
)
def test_bad_spec_values_are_song_build_errors(spec: dict) -> None:
    base = {"tracks": [{"name": "Bass"}], "scenes": ["Intro"]}
    with pytest.raises(SongBuildError):
        compile_song_build_plan(
            {**base, **spec},
            song_info={"tempo": 120.0},
            tracks_payload={"tracks": []},
            scenes_payload={"scenes": []},
        )


def test_a_song_spec_that_is_not_utf8_is_a_song_build_error(tmp_path: Path) -> None:
    from ableton_cli.song_build import load_song_spec

    path = tmp_path / "song.json"
    path.write_bytes('{"name": "é"}'.encode("latin-1"))
    with pytest.raises(SongBuildError, match="could not be read"):
        load_song_spec(path)
