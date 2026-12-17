from __future__ import annotations

import sys
from types import SimpleNamespace as NS

import pytest

from remote_script.AbletonCliRemote.command_backend import CommandError, dispatch_command
from remote_script.AbletonCliRemote.live_backend import LiveBackend
from remote_script.AbletonCliRemote.live_backend_parts.lom_extended import (
    METHODS,
    PROPS,
    _serialize,
    _to_live,
)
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
    state = backend.record_set({"punch_in": True})
    assert state["punch_in"] is True and state["count_in"] == 0
    with pytest.raises(CommandError):
        backend.capture_midi()


def test_record_set_count_in_is_rejected_before_any_flag(live) -> None:  # noqa: ANN001
    backend, surface, _track = live
    song = surface.song()
    song.session_record = False
    song.arrangement_overdub = False
    song.punch_in = False
    song.punch_out = False
    song.count_in_duration = 0

    with pytest.raises(CommandError) as exc_info:
        dispatch_command(backend, "record_set", {"punch_in": True, "count_in": 2})

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}
    assert song.punch_in is False and song.count_in_duration == 0


def test_duplicate_loop_and_crop_reject_audio_clips(live) -> None:  # noqa: ANN001
    backend, _surface, track = live
    clip = track.clip_slots[0].clip
    clip.is_audio_clip = True

    with pytest.raises(CommandError) as duplicate_exc:
        backend.clip_duplicate_loop(2, 0)
    with pytest.raises(CommandError) as crop_exc:
        backend.clip_crop(2, 0)

    assert duplicate_exc.value.code == "INVALID_ARGUMENT"
    assert duplicate_exc.value.details is None
    assert "MIDI" in duplicate_exc.value.hint
    assert crop_exc.value.code == "INVALID_ARGUMENT"
    assert crop_exc.value.details == {"reason": "not_supported_by_live_api"}
    assert clip.calls == [] and clip.length == 4.0


def test_every_enum_row_lists_names_and_rejects_others() -> None:
    method_params = [
        (f"{kind}.{name}", param)
        for kind, methods in METHODS.items()
        for name, method in methods.items()
        for param in method.params
    ]
    rows = [(name, prop) for props in PROPS.values() for name, prop in props.items()]
    for name, prop in [*rows, *method_params]:
        if prop.kind == "enum":
            assert prop.names, name
            assert _to_live(name, prop, prop.names[-1]) == len(prop.names) - 1
    assert set(METHODS) <= set(PROPS)


def test_device_kind_reads_only_what_the_device_has(live) -> None:  # noqa: ANN001
    backend, _surface, track = live
    looper = NS(
        name="Looper",
        overdub_after_record=True,
        record_length_index=2,
        record_length_list=("x", "1 Bar", "2 Bars"),
        view=NS(is_collapsed=False),
        calls=[],
    )
    looper.double_speed = lambda: looper.calls.append("double_speed")
    track.devices.append(looper)
    target = {"kind": "device", "track": 2, "device": 1}
    values = backend.lom_get(target)["values"]
    assert values == {
        "is_collapsed": False,
        "overdub_after_record": True,
        "record_length_index": 2,
        "record_length_list": ["x", "1 Bar", "2 Bars"],
    }
    assert backend.lom_set(target, "is_collapsed", True)["undo"] is False
    assert looper.view.is_collapsed is True
    with pytest.raises(CommandError) as missing:
        backend.lom_set(target, "oversample", True)  # an EQ Eight property
    assert "not available on this object" in missing.value.message
    with pytest.raises(CommandError):
        backend.lom_set(target, "record_length_list", ["1 Bar"])
    assert backend.lom_call(target, "double_speed", [])["result"] is None
    with pytest.raises(CommandError):
        backend.lom_call(target, "copy_pad", [0, 1])  # the Looper has no copy_pad
    assert looper.calls == ["double_speed"]


def test_simpler_sample_and_application_holders(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    sample = NS(slicing_style=0, slicing_sensitivity=0.5, slices=(100, 2000), cleared=False)
    sample.clear_slices = lambda: setattr(sample, "cleared", True)
    inserted: list[object] = []
    sample.insert_slice = inserted.append
    simpler = NS(playback_mode=2, retrigger=False, sample=sample)
    track.devices.append(simpler)
    target = {"kind": "simpler", "track": 2, "device": 1}
    backend.lom_set(target, "slicing_style", "manual")
    values = backend.lom_get(target)["values"]
    assert values["slicing_style"] == "manual" and sample.slicing_style == 3
    assert values["slices"] == [100, 2000] and values["playback_mode"] == "slicing"
    backend.lom_call(target, "clear_slices", [])
    assert sample.cleared is True
    backend.lom_call(target, "insert_slice", [1000])
    assert inserted == [1000] and type(inserted[0]) is int

    app = surface.application()
    app.open_dialog_count = 1
    app.current_dialog_message = "Save changes?"
    pressed: list[int] = []
    app.press_current_dialog_button = pressed.append
    app.get_version_string = lambda: "12.4.6"
    values = backend.lom_get({"kind": "application"})["values"]
    assert values == {"open_dialog_count": 1, "current_dialog_message": "Save changes?"}
    backend.lom_call({"kind": "application"}, "press_current_dialog_button", [2])
    assert pressed == [2]
    version = backend.lom_call({"kind": "application"}, "get_version_string", [])
    assert version["result"] == "12.4.6"


def test_lom_call_validates_before_calling(live) -> None:  # noqa: ANN001
    backend, surface, _track = live
    song = surface.song()
    scrubbed: list[float] = []
    song.scrub_by = scrubbed.append
    assert backend.lom_call({"kind": "song"}, "scrub_by", [-2])["args"] == [-2]
    assert scrubbed == [-2.0]
    for method, args in (("scrub_by", []), ("scrub_by", ["far"]), ("delete_track", [0])):
        with pytest.raises(CommandError) as refused:
            backend.lom_call({"kind": "song"}, method, args)
        assert refused.value.code == "INVALID_ARGUMENT"
    assert scrubbed == [-2.0]

    def refuse() -> None:
        raise RuntimeError("Maximum number of macros reached")

    song.jump_to_next_cue = refuse
    with pytest.raises(CommandError) as refused:
        backend.lom_call({"kind": "song"}, "jump_to_next_cue", [])
    assert refused.value.code == "INVALID_ARGUMENT"
    assert "Maximum number of macros" in refused.value.message

    with pytest.raises(CommandError) as bad_args:
        dispatch_command(backend, "lom_call", {"kind": "song", "method": "scrub_by", "args": "-2"})
    assert bad_args.value.code == "INVALID_ARGUMENT"


def test_lom_set_maps_live_refusal_to_invalid_argument(live) -> None:  # noqa: ANN001
    backend, _surface, track = live

    class OneChainRack:
        @property
        def is_showing_chains(self) -> bool:
            return False

        @is_showing_chains.setter
        def is_showing_chains(self, _value: bool) -> None:
            raise RuntimeError("Rack needs at least 2 chains to show in-line mixer")

    track.devices.append(OneChainRack())
    target = {"kind": "device", "track": 2, "device": len(track.devices) - 1}
    with pytest.raises(CommandError) as refused:
        backend.lom_set(target, "is_showing_chains", True)
    assert refused.value.code == "INVALID_ARGUMENT"
    assert "at least 2 chains" in refused.value.message


def test_conversions_take_the_song_target_and_enum_member(live, monkeypatch) -> None:  # noqa: ANN001
    backend, surface, track = live
    calls: list[tuple[object, ...]] = []

    class Member(int):
        """Stands in for a Live enum member, which converts to its int value."""

    melody = Member(1)
    conversions = NS(
        AudioToMidiType=NS(
            harmony_to_midi=Member(0), melody_to_midi=melody, drums_to_midi=Member(2)
        ),
        audio_to_midi_clip=lambda *args: calls.append(args),
        move_devices_on_track_to_new_drum_rack_pad=lambda *args: calls.append(args),
    )
    monkeypatch.setitem(sys.modules, "Live", NS(Conversions=conversions))
    backend.lom_call(_clip_target(), "audio_to_midi_clip", ["melody_to_midi"])
    backend.lom_call({"kind": "song"}, "move_devices_on_track_to_new_drum_rack_pad", [2])
    song, clip = surface.song(), track.clip_slots[0].clip
    assert calls == [(song, clip, 1), (song, 2)] and calls[0][2] is melody
    with pytest.raises(CommandError):
        backend.lom_call(_clip_target(), "audio_to_midi_clip", ["vocals_to_midi"])
    with pytest.raises(CommandError) as unsupported:
        backend.lom_call(_clip_target(), "create_midi_track_with_simpler", [])
    assert "not available" in unsupported.value.message
    assert len(calls) == 2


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


def test_lom_serializes_live_objects_and_value_objects() -> None:
    class BeatTime:
        bars, beats, sub_division, ticks = 2, 1, 3, 0

        def __str__(self) -> str:  # a method must not leak into the dict
            return "2.1.3"

    pad = NS(name="C1", note=36)
    assert _serialize([1, (2.5, "x"), None]) == [1, [2.5, "x"], None]
    assert _serialize(pad) == {"class": "SimpleNamespace", "name": "C1", "note": 36}
    assert _serialize(BeatTime()) == {
        "class": "BeatTime",
        "bars": 2,
        "beats": 1,
        "sub_division": 3,
        "ticks": 0,
    }


def test_lom_new_kinds_resolve_targets(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    song = surface.song()
    param = NS(name="Freq", value=0.5, min=0.0, max=1.0, is_quantized=False)
    track.devices[0].parameters = [param]
    lane = NS(name="Take 1", arrangement_clips=[NS(name="Vox")])
    track.take_lanes = [lane]
    song.groove_pool = NS(grooves=[NS(name="Swing", timing_amount=50.0)])
    song.cue_points = [NS(name="Drop", time=32.0)]
    song.tuning_system = None

    values = backend.lom_get({"kind": "parameter", "track": 2, "device": 0, "parameter": 0})
    assert values["values"]["name"] == "Freq"
    backend.lom_set({"kind": "parameter", "track": 2, "device": 0, "parameter": 0}, "value", 0.25)
    assert param.value == 0.25
    lane_values = backend.lom_get({"kind": "take_lane", "track": 2, "index": 0})["values"]
    assert lane_values["arrangement_clips"] == [{"class": "SimpleNamespace", "name": "Vox"}]
    backend.lom_set({"kind": "groove", "index": 0}, "timing_amount", 75.0)
    assert song.groove_pool.grooves[0].timing_amount == 75.0
    assert backend.lom_get({"kind": "cue_point", "index": 0})["values"] == {
        "name": "Drop",
        "time": 32.0,
    }
    slot = backend.lom_get({"kind": "clip_slot", "track": 2, "clip": 0})["values"]
    assert slot["has_clip"] is True
    for target in (
        {"kind": "cue_point", "index": 3},
        {"kind": "take_lane", "track": 2, "index": 1},
        {"kind": "tuning_system"},
    ):
        with pytest.raises(CommandError) as missing:
            backend.lom_get(target)
        assert missing.value.code == "INVALID_ARGUMENT"


def test_lom_call_optional_list_and_object_arguments(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    fired: list[tuple] = []
    track.clip_slots[0].fire = lambda *args: fired.append(args)
    slot = {"kind": "clip_slot", "track": 2, "clip": 0}
    backend.lom_call(slot, "fire", [])
    backend.lom_call(slot, "fire", [4, 1])
    assert fired == [(), (4.0, 1)]
    with pytest.raises(CommandError):
        backend.lom_call(slot, "fire", [4, 1, True, 9])

    copied: list[object] = []
    track.clip_slots[0].duplicate_clip_to = copied.append
    track.clip_slots.append(NS(has_clip=False))
    backend.lom_call(slot, "duplicate_clip_to", [[2, 1]])
    assert copied == [track.clip_slots[1]]
    with pytest.raises(CommandError):
        backend.lom_call(slot, "duplicate_clip_to", [[2]])

    param = NS(name="Cutoff")
    track.devices[0].parameters = [param]
    modulated: list[object] = []
    track.devices[0].add_parameter_to_modulation_matrix = modulated.append
    backend.lom_call(
        {"kind": "device", "track": 2, "device": 0}, "add_parameter_to_modulation_matrix", [0]
    )
    assert modulated == [param]

    tuning = NS(name="Pelog", note_tunings=[0.0, 100.0])
    surface.song().tuning_system = tuning
    backend.lom_set({"kind": "tuning_system"}, "note_tunings", [0, 120.5])
    assert tuning.note_tunings == [0.0, 120.5]
    with pytest.raises(CommandError):
        backend.lom_set({"kind": "tuning_system"}, "note_tunings", "0 120")


def test_lom_query_runs_only_read_only_methods(live) -> None:  # noqa: ANN001
    backend, surface, _track = live
    song = surface.song()
    song.get_current_beats_song_time = lambda: NS(name="1.1.1")
    song.jump_to_next_cue = lambda: None
    result = backend.lom_query({"kind": "song"}, "get_current_beats_song_time", [])
    assert result["result"] == {"class": "SimpleNamespace", "name": "1.1.1"}
    with pytest.raises(CommandError) as refused:
        backend.lom_query({"kind": "song"}, "jump_to_next_cue", [])
    assert "changes Live state" in refused.value.message
    assert backend.lom_call({"kind": "song"}, "get_current_beats_song_time", [])["result"]


def test_lom_describe_reports_unlisted_and_missing_names(live) -> None:  # noqa: ANN001
    backend, _surface, track = live
    target = {"kind": "track", "track": 2}
    described = backend.lom_describe(target)
    assert described["props"]["name"]["kind"] == "str"
    assert "stop_all_clips" in described["unlisted"]
    assert "name" not in described["unlisted"]
    assert "output_meter_left" in described["missing"]
    assert "name" not in described["missing"]
    via_handler = dispatch_command(backend, "lom_describe", {"kind": "track", "track": 2})
    assert via_handler["class"] == "SimpleNamespace"


def test_lom_envelope_kind_and_device_parameter_argument(live) -> None:  # noqa: ANN001
    backend, _surface, track = live
    param = NS(name="Cutoff")
    track.devices[0].parameters = [param]
    clip = track.clip_slots[0].clip
    envelope = NS(value_at_time=lambda time: 0.5 + time)
    clip.automation_envelope = lambda found: envelope if found is param else None
    target = {"kind": "envelope", "track": 2, "clip": 0, "device": 0, "parameter": 0}
    assert backend.lom_query(target, "value_at_time", [1.0])["result"] == 1.5

    clip.automation_envelope = lambda _found: None
    with pytest.raises(CommandError) as missing:
        backend.lom_get(target)
    assert "clip envelope set" in missing.value.hint

    shown: list[object] = []
    clip.view = NS(select_envelope_parameter=shown.append)
    backend.lom_call(_clip_target(), "select_envelope_parameter", [[2, 0, 0]])
    assert shown == [param]
    with pytest.raises(CommandError):
        backend.lom_call(_clip_target(), "select_envelope_parameter", [[2, 0]])


def test_lom_notes_by_id_and_browser_preview(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    clip = track.clip_slots[0].clip
    duplicated: list[tuple] = []
    clip.duplicate_notes_by_id = lambda *args: duplicated.append(args)
    backend.lom_call(_clip_target(), "duplicate_notes_by_id", [[1, 2]])
    backend.lom_call(_clip_target(), "duplicate_notes_by_id", [[1], 8, 12])
    assert duplicated == [([1, 2],), ([1], 8.0, 12)]
    with pytest.raises(CommandError):
        backend.lom_call(_clip_target(), "select_notes_by_id", [[1, -2]])

    item = NS(name="Drift", uri="query:Synths#Drift")
    previewed: list[object] = []
    surface.application().browser = NS(preview_item=previewed.append, hotswap_target=None)
    backend.services.browser._find_browser_item_by_uri = lambda uri: (
        item if uri == item.uri else None
    )
    backend.lom_call({"kind": "browser"}, "preview_item", ["query:Synths#Drift"])
    assert previewed == [item]
    with pytest.raises(CommandError) as unknown:
        backend.lom_call({"kind": "browser"}, "preview_item", ["query:Synths#Nope"])
    assert "browser search" in unknown.value.hint


def test_lom_live12_4_6_extended_members(live) -> None:  # noqa: ANN001
    backend, surface, track = live
    song = surface.song()
    synced: list[bool] = []
    song.sync_parameter_changes = lambda: synced.append(True)
    song.view = NS(
        mod_mapping_device=NS(name="LFO"),
        mod_mapping_parameter=NS(name="Cutoff"),
    )
    song_vals = backend.lom_get({"kind": "song"})["values"]
    assert song_vals["mod_mapping_device"] == {"class": "SimpleNamespace", "name": "LFO"}
    assert song_vals["mod_mapping_parameter"] == {"class": "SimpleNamespace", "name": "Cutoff"}
    backend.lom_call({"kind": "song"}, "sync_parameter_changes", [])
    assert synced == [True]

    inserted: list[tuple] = []
    chain = track.devices[0].chains[0]
    chain.insert_device = lambda *args: inserted.append(args)
    backend.lom_call(
        {"kind": "chain", "track": 2, "device": 0, "chain": 0}, "insert_device", ["EQ Eight"]
    )
    backend.lom_call(
        {"kind": "chain", "track": 2, "device": 0, "chain": 0}, "insert_device", ["Compressor", 0]
    )
    assert inserted == [("EQ Eight",), ("Compressor", 0)]

    created: list[tuple] = []
    param = NS(name="Cutoff")
    track.devices[0].parameters = [param]
    track.clip_slots[0].clip.automation_envelope = lambda _p: NS(
        create_event=lambda *args: created.append(args)
    )
    backend.lom_call(
        {"kind": "envelope", "track": 2, "clip": 0, "device": 0, "parameter": 0},
        "create_event",
        [1.5, 0.75],
    )
    assert created == [(1.5, 0.75)]

    refreshed: list[bool] = []
    surface.application().browser = NS(full_refresh=lambda: refreshed.append(True))
    backend.lom_call({"kind": "browser"}, "full_refresh", [])
    assert refreshed == [True]


def test_lom_call_envelope_create_event_uses_an_event_object(live, monkeypatch) -> None:  # noqa: ANN001
    from remote_script.AbletonCliRemote import live_api

    backend, _surface, track = live
    param = NS(name="Cutoff")
    track.devices[0].parameters = [param]
    created: list[tuple[float, float]] = []

    def create_event(*args: object) -> None:
        if len(args) != 1:
            raise TypeError("Python argument types did not match C++ signature")
        created.append((args[0].time, args[0].value))  # type: ignore[attr-defined]

    envelope = NS(create_event=create_event)
    track.clip_slots[0].clip.automation_envelope = lambda _found: envelope
    monkeypatch.setattr(
        live_api, "Live", NS(Envelope=NS(EnvelopeEvent=lambda t, v: NS(time=t, value=v)))
    )
    target = {"kind": "envelope", "track": 2, "clip": 0, "device": 0, "parameter": 0}

    backend.lom_call(target, "create_event", [2.0, 0.4])

    assert created == [(2.0, 0.4)]
