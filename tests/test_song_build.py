from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.song_build import compile_song_build_plan

runner = CliRunner()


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

    def song_info(self) -> dict[str, Any]:
        return {"tempo": 120.0}

    def list_tracks(self) -> dict[str, Any]:
        return {"tracks": []}

    def list_scenes(self) -> dict[str, Any]:
        return {"scenes": []}

    def execute_batch(self, steps: list[dict[str, Any]]) -> dict[str, Any]:
        self.batches.append(steps)
        return {"step_count": len(steps), "completed_steps": len(steps)}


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
