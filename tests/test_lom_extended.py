from __future__ import annotations

from types import SimpleNamespace as NS

import pytest

from remote_script.AbletonCliRemote.command_backend import CommandError
from remote_script.AbletonCliRemote.live_backend import LiveBackend
from remote_script.AbletonCliRemote.live_backend_parts.lom_extended import PROPS, _to_live
from tests.test_live_backend import _SurfaceStub


@pytest.fixture
def live() -> tuple[LiveBackend, _SurfaceStub, NS]:
    surface = _SurfaceStub()
    song = surface.song()
    clip = NS(
        name="Beat",
        color=0,
        launch_mode=0,
        launch_quantization=0,
        legato=False,
        velocity_amount=0.0,
        pitch_fine=0.0,
        ram_mode=False,
        signature_numerator=4,
        signature_denominator=4,
        length=4.0,
        calls=[],
    )
    clip.duplicate_loop = lambda: (
        clip.calls.append("duplicate_loop"),
        setattr(clip, "length", 8.0),
    )
    clip.crop = lambda: clip.calls.append("crop")
    chain = NS(
        name="Kick",
        color=0,
        mute=False,
        solo=False,
        mixer_device=NS(
            volume=NS(value=0.85), panning=NS(value=0.0), chain_activator=NS(value=1.0)
        ),
    )
    rack = NS(name="Rack", can_have_chains=True, chains=[chain], drum_pads=[], parameters=[])
    rack.insert_chain = lambda *a: rack.chains.append(NS(name="new"))
    track = NS(
        name="LA-smoke",
        color=0,
        fold_state=False,
        is_foldable=False,
        is_grouped=False,
        is_frozen=False,
        playing_slot_index=-1,
        current_monitoring_state=1,
        clip_slots=[NS(has_clip=True, clip=clip)],
        devices=[rack],
        stopped=False,
    )
    track.stop_all_clips = lambda: setattr(track, "stopped", True)
    song.tracks.append(track)
    return LiveBackend(surface), surface, track


def _clip_target(track: int = 2) -> dict[str, object]:
    return {"kind": "clip", "track": track, "clip": 0}


def test_clip_properties_round_trip_with_enum_names(live) -> None:  # noqa: ANN001
    backend, _surface, track = live
    result = backend.lom_set(_clip_target(), "launch_mode", "gate")
    assert result["value"] == "gate" and result["undo"] is True
    assert track.clip_slots[0].clip.launch_mode == 1
    backend.lom_set(_clip_target(), "launch_quantization", "q_bar")
    values = backend.lom_get(_clip_target())["values"]
    assert values["launch_mode"] == "gate" and values["launch_quantization"] == "q_bar"
    assert values["name"] == "Beat"

    for prop, bad in (("pitch_fine", 80.0), ("launch_mode", "loop"), ("legato", 1), ("color", -1)):
        with pytest.raises(CommandError):
            backend.lom_set(_clip_target(), prop, bad)
    with pytest.raises(CommandError) as unknown:
        backend.lom_set(_clip_target(), "follow_action_0", 1)
    assert "launch_mode" in unknown.value.hint

    class MidiClip:
        name = "Notes"

        @property
        def pitch_fine(self) -> float:
            raise RuntimeError("Pitch is only available for Audio Clips")

    track.clip_slots[0].clip = MidiClip()
    assert backend.lom_get(_clip_target())["values"] == {"name": "Notes"}


def test_track_scene_and_song_properties(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    backend.lom_set({"kind": "track", "track": 2}, "color", 0xFF0000)
    assert track.color == 0xFF0000
    with pytest.raises(CommandError):
        backend.lom_set({"kind": "track", "track": 2}, "fold_state", True)
    with pytest.raises(CommandError):
        backend.lom_set({"kind": "track", "track": 2}, "is_frozen", True)

    scene = NS(name="", color=0, tempo=120.0, tempo_enabled=False, is_empty=True)
    surface.song().scenes[0] = scene
    backend.lom_set({"kind": "scene", "scene": 0}, "tempo", 140.0)
    assert scene.tempo == 140.0
    with pytest.raises(CommandError):
        backend.lom_set({"kind": "scene", "scene": 0}, "tempo", 5.0)

    song = surface.song()
    song.loop = False
    result = backend.lom_set({"kind": "song"}, "loop", True)
    assert song.loop is True and result["value"] is True
    song.exclusive_arm = True
    assert backend.lom_set({"kind": "song"}, "exclusive_arm", False)["undo"] is False


def test_chain_mixer_values_go_through_the_parameter(live) -> None:  # noqa: ANN001
    backend, _surface, track = live
    target = {"kind": "chain", "track": 2, "device": 0, "chain": 0}
    backend.lom_set(target, "volume", 0.5)
    backend.lom_set(target, "mute", True)
    chain = track.devices[0].chains[0]
    assert chain.mixer_device.volume.value == 0.5 and chain.mute is True
    assert backend.lom_get(target)["values"]["chain_activator"] is True
    with pytest.raises(CommandError):
        backend.lom_set({**target, "chain": 3}, "mute", True)
    assert backend.chain_insert(2, 0, None)["chain_count"] == 2


def test_methods_duplicate_crop_stop_and_select(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    song = surface.song()
    with pytest.raises(CommandError):
        backend.tracks_duplicate(0)  # the fake song has no duplicate_track
    song.duplicate_track = lambda i: song.tracks.insert(i + 1, song.tracks[i])
    assert backend.tracks_duplicate(2) == {"track": 2, "new_track": 3, "track_count": 4}

    assert backend.clip_duplicate_loop(2, 0)["length"] == 8.0
    backend.clip_crop(2, 0)
    assert track.clip_slots[0].clip.calls == ["duplicate_loop", "crop"]
    backend.track_stop_clips(2)
    assert track.stopped is True

    shown: list[str] = []
    surface._app.view = NS(focus_view=shown.append, show_view=shown.append)
    backend.view_show("arranger")
    backend.view_show("detail_clip")
    assert shown == ["Arranger", "Detail/Clip"]
    with pytest.raises(CommandError):
        backend.view_show("mixer")
    picked = backend.view_select(2, 1, 0, None)["selected"]
    assert picked == {"scene": 1, "track": 2, "clip": 0}
    assert song.view.selected_track is track


def test_recording_flags_and_capture(live) -> None:  # noqa: ANN001
    backend, surface, _track = live
    song = surface.song()
    song.session_record = False
    song.arrangement_overdub = False
    song.punch_in = False
    song.punch_out = False
    song.count_in_duration = 0
    song.can_capture_midi = False
    state = backend.record_set({"punch_in": True, "count_in": 2})
    assert state["punch_in"] is True and state["count_in"] == 2
    with pytest.raises(CommandError):
        backend.capture_midi()


def test_every_enum_row_lists_names_and_rejects_others() -> None:
    for kind, props in PROPS.items():
        for name, prop in props.items():
            if prop.kind == "enum":
                assert prop.names, (kind, name)
                assert _to_live(name, prop, prop.names[-1]) == len(prop.names) - 1


def test_tracks_list_survives_a_group_track(live) -> None:  # noqa: ANN001
    backend, surface, _track = live

    class GroupTrack:
        name = "Group"
        mute = solo = False
        can_be_armed = False
        mixer_device = NS(volume=NS(value=0.85), panning=NS(value=0.0))

        @property
        def arm(self) -> bool:
            raise RuntimeError("Main and Return Tracks have no 'Arm' state!")

    surface.song().tracks[-1] = GroupTrack()  # in place of the fixture's bare track
    rows = backend.tracks_list()["tracks"]
    assert rows[-1]["name"] == "Group" and rows[-1]["arm"] is False


def test_browser_load_lands_on_a_return_track() -> None:
    surface = _SurfaceStub()
    surface.application().browser.instruments.children[0].uri = "inst:synth"
    backend = LiveBackend(surface)
    before = len(surface.song().return_tracks[1].devices)
    result = backend.load_instrument_or_effect(
        ("return", 1), uri="inst:synth", path=None, target_track_mode="existing"
    )
    assert result["loaded"] is True
    assert surface.song().view.selected_track is surface.song().return_tracks[1]
    assert len(surface.song().return_tracks[1].devices) == before + 1
