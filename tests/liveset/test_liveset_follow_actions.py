from __future__ import annotations

import json
from pathlib import Path

import pytest
from live_set_builder import SetSpec, TrackSpec, read_live_set_xml

from ableton_cli.errors import AppError
from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.ops.automation import AutomationScope
from ableton_cli.liveset.ops.follow_actions import write_follow_action


def _spec() -> SetSpec:
    return SetSpec(tracks=[TrackSpec(name="Keys", session_clips=2, arrangement_clips=2)])


def _session_clip(track, slot: int):
    return track.findall("DeviceChain/MainSequencer/ClipSlotList/ClipSlot")[slot].find(
        "ClipSlot/Value/MidiClip"
    )


def _arrangement_clip(track, index: int):
    return track.findall("DeviceChain/MainSequencer/ClipTimeable/ArrangerAutomation/Events/*")[
        index
    ]


def _follow_action(clip) -> dict[str, str]:
    return {child.tag: child.get("Value") for child in clip.find("FollowAction")}


def test_writes_session_clip_fields_and_leaves_other_clips(live_set_factory) -> None:
    document = load_live_set(live_set_factory(_spec()))
    track = document.live_set.find("Tracks")[0]

    result = write_follow_action(
        document,
        AutomationScope("track", index=0),
        scene=1,
        start=None,
        action_a="stop",
        chance_a=50,
        time=2.5,
        linked=False,
        enabled=True,
    )

    assert result["clip"] == "MidiClip"
    assert result["updated"] == [
        "FollowActionA",
        "FollowChanceA",
        "FollowTime",
        "IsLinked",
        "FollowActionEnabled",
    ]
    assert _follow_action(_session_clip(track, 1))["FollowActionA"] == "1"
    assert _follow_action(_session_clip(track, 1))["FollowChanceA"] == "50"
    assert _follow_action(_session_clip(track, 1))["FollowTime"] == "2.5"
    assert _follow_action(_session_clip(track, 0))["FollowActionA"] == "4"


def test_selects_arrangement_clip_by_start_beat(live_set_factory) -> None:
    document = load_live_set(live_set_factory(_spec()))
    track = document.live_set.find("Tracks")[0]

    write_follow_action(
        document, AutomationScope("track", index=0), scene=None, start=4.0, action_b="play-again"
    )

    assert _follow_action(_arrangement_clip(track, 1))["FollowActionB"] == "2"
    assert _follow_action(_arrangement_clip(track, 0))["FollowActionB"] == "0"


@pytest.mark.parametrize(
    ("kwargs", "message"),
    [
        ({"scene": 9, "start": None, "action_a": "stop"}, "scene index out of range"),
        ({"scene": 0, "start": None, "action_a": "bounce"}, "unknown follow action"),
        ({"scene": 0, "start": None}, "no follow-action option given"),
        ({"scene": 0, "start": None, "chance_a": 120}, "must be between 0 and 100"),
    ],
)
def test_rejects_invalid_requests(live_set_factory, kwargs, message: str) -> None:
    document = load_live_set(live_set_factory(_spec()))

    with pytest.raises(AppError, match=message):
        write_follow_action(document, AutomationScope("track", index=0), **kwargs)


def test_cli_writes_follow_action_into_new_set(
    runner, cli_app, live_set_factory, tmp_path: Path
) -> None:
    out = tmp_path / "follow.als"

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "follow-action",
            "--path",
            str(live_set_factory(_spec())),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--scene",
            "0",
            "--action-a",
            "last",
        ],
    )
    payload = json.loads(result.stdout)

    assert result.exit_code == 0, result.stdout
    assert payload["result"]["updated"] == ["FollowActionA"]
    track = read_live_set_xml(out).find("LiveSet/Tracks/MidiTrack")
    assert _follow_action(_session_clip(track, 0))["FollowActionA"] == "6"


@pytest.mark.parametrize("field", ["time", "chance_a", "chance_b"])
@pytest.mark.parametrize("value", [float("nan"), float("inf")])
def test_rejects_non_finite_numbers(live_set_factory, field: str, value: float) -> None:  # noqa: ANN001
    document = load_live_set(live_set_factory(_spec()))
    with pytest.raises(AppError) as exc:
        write_follow_action(
            document, AutomationScope("track", index=0), scene=0, start=None, **{field: value}
        )
    assert exc.value.error_code == "INVALID_ARGUMENT"
