from __future__ import annotations

import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
from live_set_builder import SetSpec, TrackSpec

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


def test_write_tempo_rewrites_the_initial_tempo_envelope_event(
    tmp_path: Path,
    live_set_factory,  # noqa: ANN001
) -> None:
    # Live plays this event, not Manual, so leaving it would reopen the set at 120.
    path = live_set_factory(SetSpec(tempo=120.0, tempo_envelope=[("-63072000", "120")]))
    document = load_live_set(path)
    write_tempo(document, 128.0)

    event = document.root.find(".//AutomationEnvelope/Automation/Events/FloatEvent")
    assert event is not None
    assert event.get("Value") == "128"
    assert event.get("Time") == "-63072000"


def test_write_tempo_refuses_two_events_even_before_beat_zero(live_set_factory) -> None:  # noqa: ANN001
    path = live_set_factory(
        SetSpec(tempo=120.0, tempo_envelope=[("-63072000", "120"), ("-1", "128")]),
    )

    with pytest.raises(Exception) as excinfo:
        write_tempo(load_live_set(path), 100.0)

    assert "automated" in excinfo.value.message  # type: ignore[attr-defined]


def _arrangement_clip(
    events: ET.Element, tag: str, time: float, end: float, *, warped: bool, name: str
) -> None:
    clip = ET.SubElement(events, tag, Id=str(len(events)), Time=repr(time))
    ET.SubElement(clip, "CurrentStart", Value=repr(time))
    ET.SubElement(clip, "CurrentEnd", Value=repr(end))
    ET.SubElement(clip, "Name", Value=name)
    if tag == "AudioClip":
        ET.SubElement(clip, "IsWarped", Value=str(warped).lower())


def _retime_set(live_set_factory):  # noqa: ANN001, ANN202
    spec = SetSpec(
        tempo=120.0,
        tempo_envelope=[("-63072000", "120")],
        tracks=[
            TrackSpec(tag="AudioTrack", id=10, name="Vox"),
            TrackSpec(tag="MidiTrack", id=11, name="Keys"),
        ],
        locators=[(64.0, "Verse")],
    )

    def mutate(root: ET.Element) -> None:
        audio, midi = root.findall("LiveSet/Tracks/*")
        lane = audio.find("DeviceChain/MainSequencer/Sample/ArrangerAutomation/Events")
        _arrangement_clip(lane, "AudioClip", 64.0, 458.65154142732268, warped=False, name="INST")
        _arrangement_clip(lane, "AudioClip", 103.789834, 120.5, warped=False, name="Ad-lib")
        _arrangement_clip(lane, "AudioClip", 32.0, 48.0, warped=True, name="Loop")
        take = ET.SubElement(
            ET.SubElement(ET.SubElement(audio, "TakeLanes"), "TakeLanes"), "TakeLane"
        )
        take_events = ET.SubElement(ET.SubElement(take, "ClipAutomation"), "Events")
        _arrangement_clip(take_events, "AudioClip", 70.0, 90.0, warped=False, name="Take 1")
        midi_lane = midi.find("DeviceChain/MainSequencer/ClipTimeable/ArrangerAutomation/Events")
        _arrangement_clip(midi_lane, "MidiClip", 16.0, 32.0, warped=False, name="Chords")
        volume_envelope = ET.SubElement(
            audio.find("AutomationEnvelopes/Envelopes"), "AutomationEnvelope", Id="0"
        )
        ET.SubElement(ET.SubElement(volume_envelope, "EnvelopeTarget"), "PointeeId", Value="999")
        volume_events = ET.SubElement(ET.SubElement(volume_envelope, "Automation"), "Events")
        ET.SubElement(volume_events, "FloatEvent", Id="0", Time="-63072000", Value="1")
        ET.SubElement(volume_events, "FloatEvent", Id="1", Time="80", Value="0.5")

    return live_set_factory(spec, mutate=mutate)


def _clip_named(root: ET.Element, name: str) -> ET.Element:
    return next(clip for clip in root.iter("AudioClip") if clip.find("Name").get("Value") == name)


def _clip_seconds(root: ET.Element, bpm: float) -> dict[str, tuple[float, float, float]]:
    """Each clip's Time, CurrentStart and CurrentEnd in seconds, by clip name."""
    seconds = {}
    for clip in [*root.iter("AudioClip"), *root.iter("MidiClip")]:
        values = (
            float(clip.get("Time")),
            float(clip.find("CurrentStart").get("Value")),
            float(clip.find("CurrentEnd").get("Value")),
        )
        seconds[clip.find("Name").get("Value")] = tuple(v * 60.0 / bpm for v in values)
    return seconds


def test_keep_seconds_keeps_every_unwarped_clip_at_the_same_seconds(
    live_set_factory,  # noqa: ANN001
) -> None:
    path = _retime_set(live_set_factory)
    before = _clip_seconds(load_live_set(path).root, 120.0)
    document = load_live_set(path)

    summary = write_tempo(document, 124.0, keep_seconds=True)

    after = _clip_seconds(document.root, 124.0)
    for name in ("INST", "Ad-lib", "Take 1"):
        assert after[name] == pytest.approx(before[name], abs=1e-6)
    # Warped and MIDI clips move their start but keep their length in beats.
    for name, length in (("Loop", 16.0), ("Chords", 16.0)):
        start, current_start, current_end = (v * 124.0 / 60.0 for v in after[name])
        assert start == pytest.approx(before[name][0] * 124.0 / 60.0)
        assert current_start == pytest.approx(start)
        assert current_end - current_start == pytest.approx(length)
    assert summary["moved_audio_clips"] == 4
    assert summary["moved_midi_clips"] == 1
    assert summary["warped_clips"] == [{"track": "Vox", "clip": "Loop"}]
    assert summary["moved_locators"] == 1
    assert summary["moved_automation_events"] == 1
    assert len(summary["warnings"]) == 2
    locator = document.live_set.find("Locators/Locators/Locator/Time")
    assert float(locator.get("Value")) == pytest.approx(64.0 * 124.0 / 120.0)
    events = document.root.findall(".//Tracks/AudioTrack/AutomationEnvelopes//FloatEvent")
    assert [event.get("Time") for event in events] == ["-63072000", repr(80.0 * 124 / 120)]


def test_keep_seconds_moves_the_anchor_beat_to_anchor_to(live_set_factory) -> None:  # noqa: ANN001
    path = _retime_set(live_set_factory)
    document = load_live_set(path)

    write_tempo(document, 124.0, keep_seconds=True, anchor_beat=64.0, anchor_to=60.0)

    clip = _clip_named(document.root, "INST")
    assert clip.get("Time") == "60"
    end = float(clip.find("CurrentEnd").get("Value"))
    assert (end - 60.0) * 60 / 124 == pytest.approx((458.65154142732268 - 64.0) * 60 / 120)


def test_keep_seconds_refuses_times_before_beat_zero_and_writes_nothing(
    live_set_factory,  # noqa: ANN001
) -> None:
    path = _retime_set(live_set_factory)
    document = load_live_set(path)

    with pytest.raises(Exception) as excinfo:
        write_tempo(document, 124.0, keep_seconds=True, anchor_beat=64.0, anchor_to=0.0)

    assert excinfo.value.error_code == "INVALID_ARGUMENT"  # type: ignore[attr-defined]
    assert _clip_named(document.root, "Loop").get("Time") == "32.0"


def test_without_keep_seconds_clips_stay_on_their_beats(live_set_factory) -> None:  # noqa: ANN001
    path = _retime_set(live_set_factory)
    document = load_live_set(path)

    summary = write_tempo(document, 124.0)

    assert "warped_clips" not in summary
    assert _clip_named(document.root, "INST").get("Time") == "64.0"


def test_keep_seconds_refuses_a_slowdown_that_overlaps_beat_locked_clips(
    live_set_factory,  # noqa: ANN001
) -> None:
    spec = SetSpec(
        tempo=120.0,
        tempo_envelope=[("-63072000", "120")],
        tracks=[TrackSpec(tag="MidiTrack", id=11, name="Keys")],
    )

    def mutate(root: ET.Element) -> None:
        (midi,) = root.findall("LiveSet/Tracks/*")
        lane = midi.find("DeviceChain/MainSequencer/ClipTimeable/ArrangerAutomation/Events")
        # Back to back at 120 BPM; at 90 BPM the second start moves to 12 but the first
        # still ends at 16.
        _arrangement_clip(lane, "MidiClip", 0.0, 16.0, warped=False, name="A")
        _arrangement_clip(lane, "MidiClip", 16.0, 32.0, warped=False, name="B")

    document = load_live_set(live_set_factory(spec, mutate=mutate))

    with pytest.raises(Exception) as excinfo:
        write_tempo(document, 90.0, keep_seconds=True)

    assert excinfo.value.error_code == "INVALID_ARGUMENT"  # type: ignore[attr-defined]
    second = next(c for c in document.root.iter("MidiClip") if c.find("Name").get("Value") == "B")
    assert second.get("Time") == "16.0"
