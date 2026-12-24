from __future__ import annotations

import copy
import inspect
import threading
import time
from dataclasses import dataclass, field, replace
from gzip import compress as gzip_compress
from pathlib import Path
from typing import Any

import pytest

from remote_script.AbletonCliRemote.command_backend import CommandError, RemoteErrorCode
from remote_script.AbletonCliRemote.effect_specs import (
    detect_effect_type,
    standard_parameter_alias_map,
)
from remote_script.AbletonCliRemote.live_backend import LiveBackend
from remote_script.AbletonCliRemote.live_backend_parts import (
    browser_search_index as browser_search_index_module,
)
from remote_script.AbletonCliRemote.live_backend_parts import (
    clip_notes as clip_notes_module,
)
from remote_script.AbletonCliRemote.live_backend_parts import (
    song_transport as song_transport_module,
)
from remote_script.AbletonCliRemote.synth_specs import detect_synth_type


@dataclass(slots=True)
class _Value:
    value: float


@dataclass(slots=True)
class _Mixer:
    volume: _Value
    panning: _Value
    sends: list[_Value] = field(default_factory=list)
    crossfader: _Value = field(default_factory=lambda: _Value(0.0))
    cue_volume: _Value = field(default_factory=lambda: _Value(0.85))


@dataclass(slots=True)
class _Parameter:
    name: str
    value: float
    min: float = 0.0
    max: float = 1.0
    is_enabled: bool = True
    is_quantized: bool = False
    original_name: str = ""


@dataclass(slots=True)
class _Device:
    name: str
    class_name: str
    parameters: list[_Parameter]
    can_have_drum_pads: bool = False
    can_have_chains: bool = False
    class_display_name: str = ""
    drum_pads: list[Any] = field(default_factory=list)
    chains: list[Any] = field(default_factory=list)

    def __post_init__(self) -> None:
        if not self.class_display_name:
            self.class_display_name = self.class_name


@dataclass(slots=True)
class _Chain:
    name: str
    devices: list[_Device] = field(default_factory=list)


class _DrumPad:
    def __init__(self, index: int) -> None:
        self.index = int(index)


# Every fake sample file holds this many frames (10 s at 48 kHz).
_FAKE_SAMPLE_FRAMES = 480_000


class _Sample:
    """Live rejects markers outside 0..length-1 ("Cannot set marker outside of the sample")."""

    def __init__(self, file_path: str) -> None:
        self.file_path = file_path
        self.length = _FAKE_SAMPLE_FRAMES
        self.sample_rate = 48_000
        self._start_marker = 0
        self._end_marker = _FAKE_SAMPLE_FRAMES - 1

    def _checked(self, value: int) -> int:
        if not 0 <= value < self.length:
            raise RuntimeError("Cannot set marker outside of the sample")
        return value

    @property
    def start_marker(self) -> int:
        return self._start_marker

    @start_marker.setter
    def start_marker(self, value: int) -> None:
        self._start_marker = self._checked(value)

    @property
    def end_marker(self) -> int:
        return self._end_marker

    @end_marker.setter
    def end_marker(self, value: int) -> None:
        self._end_marker = self._checked(value)


class _Simpler:
    def __init__(self) -> None:
        self.name = "Simpler"
        self.class_name = "OriginalSimpler"
        self.parameters: list[_Parameter] = []
        self.sample: _Sample | None = None

    def replace_sample(self, file_path: str) -> None:
        self.sample = _Sample(file_path)


class _DrumChain:
    """Mirrors Live 12.3+ DrumChain: in_note picks the pad, insert_device adds devices."""

    def __init__(self) -> None:
        self.name = "Chain"
        self.in_note = -1
        self.devices: list[Any] = []

    def insert_device(self, device_name: str, target_index: int = -1) -> None:
        if device_name != "Simpler":
            raise RuntimeError(f"unknown device {device_name!r}")
        self.devices.append(_Simpler())


class _DrumRack:
    def __init__(self) -> None:
        self.name = "Drum Rack"
        self.class_name = "DrumGroupDevice"
        self.class_display_name = "Drum Rack"
        self.parameters = [_Parameter("Macro 1", 0.5)]
        self.can_have_drum_pads = True
        self.can_have_chains = True
        self.drum_pads = [_DrumPad(index) for index in range(128)]
        self.chains: list[_DrumChain] = []

    def insert_chain(self, index: int | None = None) -> None:
        self.chains.append(_DrumChain())


@dataclass(slots=True)
class _MidiNote:
    note_id: int
    pitch: int
    start_time: float
    duration: float
    velocity: int
    mute: bool
    probability: float = 1.0
    velocity_deviation: float = 0.0
    release_velocity: int = 64


@dataclass(slots=True)
class _FakeNoteSpec:
    """Stands in for ``Live.Clip.MidiNoteSpecification`` in tests."""

    pitch: int
    start_time: float
    duration: float
    velocity: int
    mute: bool = False
    probability: float = 1.0
    velocity_deviation: float = 0.0
    release_velocity: int = 64


class _NoteVector(list):
    """Stands in for Live's C++ note vector returned by get_notes_extended."""


class _ExtendedNoteMixin:
    """Shared Live 12+ note-API fake behavior for session/arrangement clips."""

    _notes: list[_MidiNote]
    _next_note_id: int

    def set_notes(self, notes: tuple[tuple[int, float, float, int, bool], ...]) -> None:
        for pitch, start_time, duration, velocity, mute in notes:
            self._notes.append(
                _MidiNote(
                    note_id=self._next_note_id,
                    pitch=int(pitch),
                    start_time=float(start_time),
                    duration=float(duration),
                    velocity=int(velocity),
                    mute=bool(mute),
                )
            )
            self._next_note_id += 1

    def add_new_notes(self, specs: tuple[Any, ...]) -> None:
        for spec in specs:
            self._notes.append(
                _MidiNote(
                    note_id=self._next_note_id,
                    pitch=int(spec.pitch),
                    start_time=float(spec.start_time),
                    duration=float(spec.duration),
                    velocity=int(spec.velocity),
                    mute=bool(spec.mute),
                    probability=float(spec.probability),
                    velocity_deviation=float(spec.velocity_deviation),
                    release_velocity=int(spec.release_velocity),
                )
            )
            self._next_note_id += 1

    def apply_note_modifications(self, notes: _NoteVector) -> None:
        # Live 12.4 rejects anything but the vector get_notes_extended returned.
        if not isinstance(notes, _NoteVector):
            raise TypeError(
                "Python argument types in Clip.apply_note_modifications(Clip, "
                f"{type(notes).__name__}) did not match C++ signature"
            )
        by_id = {note.note_id: index for index, note in enumerate(self._notes)}
        for updated in notes:
            index = by_id.get(int(updated.note_id))
            if index is None:
                continue
            self._notes[index] = _MidiNote(
                note_id=int(updated.note_id),
                pitch=int(updated.pitch),
                start_time=float(updated.start_time),
                duration=float(updated.duration),
                velocity=int(updated.velocity),
                mute=bool(updated.mute),
                probability=float(updated.probability),
                velocity_deviation=float(updated.velocity_deviation),
                release_velocity=int(updated.release_velocity),
            )

    def get_notes_extended(
        self,
        from_pitch: int = 0,
        pitch_span: int = 128,
        from_time: float = 0.0,
        time_span: float | None = None,
    ) -> _NoteVector:
        to_pitch = from_pitch + pitch_span
        to_time = None if time_span is None else from_time + time_span
        notes = _NoteVector()
        for note in self._notes:
            pitch = int(note.pitch)
            start_time = float(note.start_time)
            if pitch < from_pitch or pitch >= to_pitch:
                continue
            if start_time < from_time:
                continue
            if to_time is not None and start_time >= to_time:
                continue
            # Return a copy: real Live note objects are only committed back
            # to the clip via apply_note_modifications, not by mutating the
            # objects returned from get_notes_extended in place.
            notes.append(replace(note))
        return notes

    def remove_notes_by_id(self, note_ids: list[int]) -> None:
        remove_set = {int(value) for value in note_ids}
        self._notes = [note for note in self._notes if int(note.note_id) not in remove_set]


@dataclass(slots=True)
class _ArrangementClip(_ExtendedNoteMixin):
    name: str
    start_time: float
    length: float
    is_audio_clip: bool
    is_midi_clip: bool
    file_path: str | None = None
    groove: str | None = None
    groove_amount: float = 0.5
    _notes: list[_MidiNote] = field(default_factory=list)
    _next_note_id: int = 1


class _ArrangementAudioClip:
    """Live arrangement audio clip: `length` is read-only and follows the loop."""

    def __init__(self, name: str, start_time: float, file_path: str) -> None:
        self.name = name
        self.start_time = float(start_time)
        self.file_path = file_path
        self.is_audio_clip = True
        self.is_midi_clip = False
        self.warping = True
        self.looping = True
        # Live sizes a new clip to the file's warped length, not the requested one.
        self.loop_start = 0.0
        self.loop_end = 8.0
        self.start_marker = 0.0
        self.end_marker = 8.0
        self.groove: str | None = None
        self.groove_amount = 0.5
        self.color = 0
        self.color_index = 0
        self.gain = 0.4
        self.pitch_coarse = 0
        self.pitch_fine = 0.0
        self.warp_mode = 0
        self.launch_mode = 0
        self.launch_quantization = 0
        self.legato = False
        self.muted = False
        self.ram_mode = False
        self.has_envelopes = False

    @property
    def length(self) -> float:
        return self.loop_end - self.loop_start

    @property
    def end_time(self) -> float:
        return self.start_time + self.length


class _SessionAudioClip(_ArrangementAudioClip):
    """Session audio clip: same props, start_time is unused in a slot."""

    def __init__(self, file_path: str) -> None:
        super().__init__(Path(file_path).stem, 0.0, file_path)


class _LoopEndIgnoringArrangementAudioClip(_ArrangementAudioClip):
    """Live accepts some loop_end writes without raising but leaves the loop as is."""

    def __setattr__(self, name: str, value: Any) -> None:
        if name == "loop_end" and hasattr(self, "loop_end"):
            return
        super().__setattr__(name, value)


class _Clip(_ExtendedNoteMixin):
    def __init__(
        self,
        length: float,
        name: str = "",
        *,
        is_audio_clip: bool = False,
        is_midi_clip: bool = True,
        start_marker: float = 0.0,
        end_marker: float | None = None,
        file_path: str | None = None,
    ) -> None:
        self.name = name or "Clip"
        self.length = float(length)
        self.is_audio_clip = bool(is_audio_clip)
        self.is_midi_clip = bool(is_midi_clip)
        self.start_marker = float(start_marker)
        self.end_marker = float(end_marker) if end_marker is not None else float(length)
        self.file_path = file_path
        self.color = 0
        self.is_playing = False
        self.is_recording = False
        self.muted = False
        self.groove: str | None = None
        self.groove_amount = 0.5
        self._notes: list[_MidiNote] = []
        self._next_note_id = 1

    @property
    def notes(self) -> tuple[tuple[int, float, float, int, bool], ...]:
        return tuple(
            (
                int(note.pitch),
                float(note.start_time),
                float(note.duration),
                int(note.velocity),
                bool(note.mute),
            )
            for note in self._notes
        )


class _ClipSlot:
    def __init__(self) -> None:
        self.clip: _Clip | _SessionAudioClip | None = None
        self.has_stop_button = True

    @property
    def has_clip(self) -> bool:
        return self.clip is not None

    def create_clip(self, length: float) -> None:
        if self.has_clip:
            raise RuntimeError("slot occupied")
        self.clip = _Clip(length=length, is_audio_clip=False, is_midi_clip=True)

    def delete_clip(self) -> None:
        self.clip = None

    def create_audio_clip(self, path: str) -> None:
        if self.has_clip:
            raise RuntimeError("slot occupied")
        self.clip = _SessionAudioClip(str(path))

    def duplicate_clip_to(self, target: _ClipSlot) -> None:
        target.clip = copy.deepcopy(self.clip)

    def fire(self) -> None:
        # Real Ableton Live allows firing an empty slot on an armed,
        # record-enabled track to start recording; the fake does not model
        # recording, so firing an empty slot is simply a no-op here.
        if self.has_clip:
            assert self.clip is not None
            self.clip.is_playing = True

    def stop(self) -> None:
        if not self.has_clip:
            return
        assert self.clip is not None
        self.clip.is_playing = False


@dataclass(slots=True)
class _Track:
    name: str
    has_audio_input: bool
    has_midi_input: bool
    mute: bool = False
    solo: bool = False
    arm: bool = False
    mixer_device: _Mixer = field(
        default_factory=lambda: _Mixer(
            volume=_Value(0.75),
            panning=_Value(0.0),
            sends=[_Value(0.1), _Value(0.2), _Value(0.3)],
        )
    )
    clip_slots: list[_ClipSlot] = field(default_factory=lambda: [_ClipSlot(), _ClipSlot()])
    devices: list[_Device] = field(
        default_factory=lambda: [_Device("Utility", "AudioEffect", [_Parameter("Gain", 0.0)])]
    )
    arrangement_clips: list[_ArrangementClip | _ArrangementAudioClip] = field(default_factory=list)
    arrangement_midi_clips: list[tuple[float, float]] = field(default_factory=list)
    arrangement_audio_clips: list[tuple[str, float]] = field(default_factory=list)
    input_routing_type: str = "Ext. In"
    input_routing_channel: str = "1/2"
    available_input_routing_types: list[str] = field(default_factory=lambda: ["Ext. In"])
    available_input_routing_channels: list[str] = field(default_factory=lambda: ["1/2", "3/4"])
    output_routing_type: str = "Master"
    output_routing_channel: str = "1/2"
    available_output_routing_types: list[str] = field(default_factory=lambda: ["Master"])
    available_output_routing_channels: list[str] = field(default_factory=lambda: ["1/2", "3/4"])
    arrangement_audio_clip_type: type[_ArrangementAudioClip] = _ArrangementAudioClip

    def create_midi_clip(self, start_time: float, length: float) -> None:
        normalized_start = float(start_time)
        normalized_length = float(length)
        self.arrangement_midi_clips.append((normalized_start, normalized_length))
        # Live keeps arrangement_clips in start-time order.
        insert_at = sum(1 for clip in self.arrangement_clips if clip.start_time <= normalized_start)
        self.arrangement_clips.insert(
            insert_at,
            _ArrangementClip(
                name=f"MIDI {len(self.arrangement_clips)}",
                start_time=normalized_start,
                length=normalized_length,
                is_audio_clip=False,
                is_midi_clip=True,
            ),
        )

    def create_audio_clip(self, path: str, start_time: float) -> None:
        normalized_start = float(start_time)
        self.arrangement_audio_clips.append((str(path), normalized_start))
        insert_at = sum(1 for clip in self.arrangement_clips if clip.start_time <= normalized_start)
        self.arrangement_clips.insert(
            insert_at, self.arrangement_audio_clip_type(str(path), normalized_start, str(path))
        )

    def delete_clip(self, clip: Any) -> None:
        self.arrangement_clips.remove(clip)


@dataclass(slots=True)
class _BrowserItem:
    name: str
    uri: str
    is_device: bool = False
    is_loadable: bool = False
    children: list[_BrowserItem] = field(default_factory=list)
    length_beats: float | None = None

    @property
    def is_folder(self) -> bool:
        return bool(self.children)


class _UriValue:
    def __init__(self, value: str) -> None:
        self._value = value

    def __str__(self) -> str:
        return self._value


class _Browser:
    def __init__(self, song: _Song) -> None:
        self._song = song
        self.instruments = _BrowserItem(
            name="Instruments",
            uri="cat:instruments",
            children=[
                _BrowserItem(name="Synth", uri="inst:synth", is_device=True, is_loadable=True),
            ],
        )
        self.sounds = _BrowserItem(
            name="Sounds",
            uri="cat:sounds",
            children=[
                _BrowserItem(
                    name="Bass Loop.alc",
                    uri="clip:bass-loop-alc",
                    is_device=False,
                    is_loadable=True,
                ),
                _BrowserItem(
                    name="Bass Loop.wav",
                    uri="audio:bass-loop-wav",
                    is_device=False,
                    is_loadable=True,
                    length_beats=4.0,
                ),
                _BrowserItem(
                    name="Unsupported.mp3",
                    uri="audio:unsupported-mp3",
                    is_device=False,
                    is_loadable=True,
                    length_beats=4.0,
                ),
            ],
        )
        self.drums = _BrowserItem(
            name="Drums",
            uri="cat:drums",
            children=[
                _BrowserItem(
                    name="Rack",
                    uri="rack:drums",
                    is_device=True,
                    is_loadable=True,
                ),
                _BrowserItem(
                    name="Kits",
                    uri="folder:kits",
                    children=[
                        _BrowserItem(
                            name="Acoustic Kit",
                            uri="kit:acoustic",
                            is_device=True,
                            is_loadable=True,
                        )
                    ],
                ),
            ],
        )
        self.audio_effects = _BrowserItem(name="Audio Effects", uri="cat:audio", children=[])
        self.midi_effects = _BrowserItem(name="MIDI Effects", uri="cat:midi", children=[])
        self.grooves = _BrowserItem(
            name="Grooves",
            uri="cat:grooves",
            children=[
                _BrowserItem(
                    name="Hip Hop Boom Bap 16ths 90 bpm.agr",
                    uri="groove:hip-hop-boom-bap-16ths-90",
                    is_device=False,
                    is_loadable=True,
                ),
                _BrowserItem(
                    name="Hip Hop Subtle 16ths 80 bpm.agr",
                    uri="groove:hip-hop-subtle-16ths-80",
                    is_device=False,
                    is_loadable=True,
                ),
            ],
        )

    def load_item(self, item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri == "rack:drums":
            target = self._song.view.selected_track
            target.devices.append(
                _Device(
                    name="Drum Rack",
                    class_name="DrumGroupDevice",
                    parameters=[_Parameter("Macro 1", 0.5)],
                    can_have_drum_pads=True,
                    can_have_chains=True,
                    class_display_name="Drum Rack",
                    drum_pads=[_DrumPad(index) for index in range(128)],
                )
            )
            return

        if uri.startswith("clip:"):
            selected_scene = self._song.view.selected_scene
            if selected_scene is None:
                self._song.tracks.append(
                    _Track(name=str(item.name), has_audio_input=False, has_midi_input=True)
                )
                return

            target_track = self._song.view.selected_track
            scene_index = list(self._song.scenes).index(selected_scene)
            while scene_index >= len(target_track.clip_slots):
                target_track.clip_slots.append(_ClipSlot())
            slot = target_track.clip_slots[scene_index]
            if not slot.has_clip:
                slot.create_clip(length=2.0)
            assert slot.clip is not None
            slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
            slot.clip.groove = "groove:hip-hop-boom-bap-16ths-90"
            slot.clip.groove_amount = 0.5
            target_track.name = str(item.name)
            return

        target = self._song.view.selected_track
        target.devices.append(
            _Device(
                name=item.name,
                class_name="LoadedDevice",
                parameters=[_Parameter("Macro 1", 0.5)],
            )
        )


class _ExternalMidiClipItem:
    def __init__(self, *, uri: str, file_path: str) -> None:
        self.name = Path(file_path).name
        self.uri = uri
        self.is_device = False
        self.is_loadable = True
        self.children: list[Any] = []
        self.file_path = file_path


@dataclass(slots=True)
class _SongView:
    selected_track: _Track
    selected_scene: _Scene | None = None
    highlighted_clip_slot: _ClipSlot | None = None


class _Song:
    def __init__(self) -> None:
        self.tempo = 120.0
        self.is_playing = False
        self.current_song_time = 4.0
        self.signature_numerator = 4
        self.signature_denominator = 4
        self.tracks = [
            _Track(name="Track 1", has_audio_input=False, has_midi_input=True),
            _Track(name="Track 2", has_audio_input=True, has_midi_input=False),
        ]
        self.return_tracks: list[_Track] = [
            _Track(name="Reverb", has_audio_input=False, has_midi_input=False),
            _Track(name="Delay", has_audio_input=False, has_midi_input=False),
        ]
        self.scenes = [_Scene("Scene 1"), _Scene("Scene 2")]
        self.master_track = _Track(
            name="Master",
            has_audio_input=False,
            has_midi_input=False,
            clip_slots=[],
            devices=[_Device("Limiter", "AudioEffect", [_Parameter("Threshold", 0.0)])],
        )
        self.view = _SongView(selected_track=self.tracks[0], selected_scene=self.scenes[0])
        self.stop_all_clips_calls = 0
        self.cue_routing = "Master"
        self.available_cue_routings = ["Master", "Ext. Out"]
        self.metronome = False
        self.playback_calls: list[str] = []
        self.last_stop_time = 0.0
        self.undo_steps_begun = 0
        self.undo_steps_ended = 0

    def tap_tempo(self) -> None:
        self.tempo = 132.0

    def capture_and_insert_scene(self) -> None:
        self.scenes.append(_Scene("Captured"))

    def start_playing(self) -> None:
        self.playback_calls.append("start_playing")
        self.is_playing = True

    def continue_playing(self) -> None:
        # Live resumes from where playback last stopped, ignoring a playhead
        # moved while stopped.
        self.playback_calls.append("continue_playing")
        if not self.is_playing:
            self.current_song_time = self.last_stop_time
        self.is_playing = True

    def stop_playing(self) -> None:
        self.is_playing = False

    def stop_all_clips(self) -> None:
        self.stop_all_clips_calls += 1

    def create_midi_track(self, index: int) -> None:
        target = _Track(name="MIDI", has_audio_input=False, has_midi_input=True)
        if index == -1:
            self.tracks.append(target)
            return
        self.tracks.insert(index, target)

    def create_audio_track(self, index: int) -> None:
        target = _Track(name="Audio", has_audio_input=True, has_midi_input=False)
        if index == -1:
            self.tracks.append(target)
            return
        self.tracks.insert(index, target)

    def begin_undo_step(self) -> None:
        self.undo_steps_begun += 1

    def end_undo_step(self) -> None:
        self.undo_steps_ended += 1

    def create_scene(self, index: int) -> None:
        # Live inserts a clip slot on every track along with the scene.
        target = _Scene("Scene")
        self.scenes.insert(index, target)
        for track in self.tracks:
            track.clip_slots.insert(index, _ClipSlot())

    def delete_track(self, index: int) -> None:
        del self.tracks[index]

    def delete_scene(self, index: int) -> None:
        del self.scenes[index]
        for track in self.tracks:
            del track.clip_slots[index]


class _TrackProxy:
    __slots__ = ("_target",)

    def __init__(self, target: _Track) -> None:
        object.__setattr__(self, "_target", target)

    def __getattr__(self, name: str) -> Any:
        return getattr(self._target, name)

    def __setattr__(self, name: str, value: Any) -> None:
        setattr(self._target, name, value)


class _ParameterProxy:
    __slots__ = ("_target",)

    def __init__(self, target: _Parameter) -> None:
        object.__setattr__(self, "_target", target)

    def __getattr__(self, name: str) -> Any:
        return getattr(self._target, name)

    def __setattr__(self, name: str, value: Any) -> None:
        setattr(self._target, name, value)


class _DeviceProxy:
    __slots__ = ("_target",)

    def __init__(self, target: _Device) -> None:
        object.__setattr__(self, "_target", target)

    def __getattr__(self, name: str) -> Any:
        if name == "parameters":
            return [_ParameterProxy(parameter) for parameter in self._target.parameters]
        return getattr(self._target, name)

    def __setattr__(self, name: str, value: Any) -> None:
        setattr(self._target, name, value)


@dataclass(slots=True)
class _TrackView:
    selected_device: Any | None


class _NestedProxyTrackProxy(_TrackProxy):
    def __getattr__(self, name: str) -> Any:
        if name == "devices":
            return [_DeviceProxy(device) for device in self._target.devices]
        if name == "view":
            selected_device = self._target.devices[0] if self._target.devices else None
            if selected_device is None:
                return _TrackView(selected_device=None)
            return _TrackView(selected_device=_DeviceProxy(selected_device))
        return super().__getattr__(name)


class _OpaqueParameterProxy:
    __slots__ = ("_wrapped",)

    def __init__(self, wrapped: _Parameter) -> None:
        object.__setattr__(self, "_wrapped", wrapped)

    def __getattr__(self, name: str) -> Any:
        return getattr(self._wrapped, name)

    def __setattr__(self, name: str, value: Any) -> None:
        setattr(self._wrapped, name, value)


class _OpaqueDeviceProxy:
    __slots__ = ("_wrapped",)

    def __init__(self, wrapped: _Device) -> None:
        object.__setattr__(self, "_wrapped", wrapped)

    def __getattr__(self, name: str) -> Any:
        if name == "parameters":
            return [_OpaqueParameterProxy(parameter) for parameter in self._wrapped.parameters]
        return getattr(self._wrapped, name)

    def __setattr__(self, name: str, value: Any) -> None:
        setattr(self._wrapped, name, value)


class _OpaqueTrackProxy:
    __slots__ = ("_wrapped",)

    def __init__(self, wrapped: _Track) -> None:
        object.__setattr__(self, "_wrapped", wrapped)

    def __getattr__(self, name: str) -> Any:
        if name == "devices":
            return [_OpaqueDeviceProxy(device) for device in self._wrapped.devices]
        return getattr(self._wrapped, name)

    def __setattr__(self, name: str, value: Any) -> None:
        setattr(self._wrapped, name, value)


class _TupleArrangementTrack:
    def __init__(self, original: _Track) -> None:
        self.name = original.name
        self.has_audio_input = original.has_audio_input
        self.has_midi_input = original.has_midi_input
        self.mute = original.mute
        self.solo = original.solo
        self.arm = original.arm
        self.mixer_device = original.mixer_device
        self.clip_slots = original.clip_slots
        self.devices = original.devices
        self.arrangement_midi_clips = list(original.arrangement_midi_clips)
        self.arrangement_audio_clips = list(original.arrangement_audio_clips)
        self._arrangement_clips: list[_ArrangementClip | _ArrangementAudioClip] = list(
            original.arrangement_clips
        )

    @property
    def arrangement_clips(self) -> tuple[_ArrangementClip | _ArrangementAudioClip, ...]:
        return tuple(self._arrangement_clips)

    def create_midi_clip(self, start_time: float, length: float) -> None:
        normalized_start = float(start_time)
        normalized_length = float(length)
        self.arrangement_midi_clips.append((normalized_start, normalized_length))
        self._arrangement_clips.append(
            _ArrangementClip(
                name=f"MIDI {len(self._arrangement_clips)}",
                start_time=normalized_start,
                length=normalized_length,
                is_audio_clip=False,
                is_midi_clip=True,
            )
        )

    def create_audio_clip(self, path: str, start_time: float) -> None:
        normalized_start = float(start_time)
        normalized_path = str(path)
        self.arrangement_audio_clips.append((normalized_path, normalized_start))
        self._arrangement_clips.append(
            _ArrangementAudioClip(normalized_path, normalized_start, normalized_path)
        )

    def delete_clip(self, clip: _ArrangementClip) -> None:
        self._arrangement_clips = [
            candidate for candidate in self._arrangement_clips if candidate is not clip
        ]


class _ProxyIdentitySong(_Song):
    def __init__(self) -> None:
        self._stable_tracks: list[_Track] = []
        self.delete_calls: list[int] = []
        super().__init__()

    @property
    def tracks(self) -> list[_TrackProxy]:
        return [_TrackProxy(track) for track in self._stable_tracks]

    @tracks.setter
    def tracks(self, value: list[_Track]) -> None:
        self._stable_tracks = list(value)

    def append_track(self, track: _Track) -> None:
        self._stable_tracks.append(track)

    def create_midi_track(self, index: int) -> None:
        target = _Track(name="MIDI", has_audio_input=False, has_midi_input=True)
        if index == -1:
            self._stable_tracks.append(target)
            return
        self._stable_tracks.insert(index, target)

    def create_audio_track(self, index: int) -> None:
        target = _Track(name="Audio", has_audio_input=True, has_midi_input=False)
        if index == -1:
            self._stable_tracks.append(target)
            return
        self._stable_tracks.insert(index, target)

    def delete_track(self, index: int) -> None:
        self.delete_calls.append(index)
        del self._stable_tracks[index]


class _ProxyIdentityDeleteGuardSong(_ProxyIdentitySong):
    def delete_track(self, index: int) -> None:
        self.delete_calls.append(index)
        if len(self._stable_tracks) <= 1:
            raise RuntimeError("cannot delete final track")
        del self._stable_tracks[index]


class _EventuallyConsistentSong(_Song):
    def __init__(self) -> None:
        self._actual_is_playing = False
        self._reported_is_playing = False
        self._stale_reads_remaining = 0
        super().__init__()

    @property
    def is_playing(self) -> bool:
        if self._stale_reads_remaining > 0:
            self._stale_reads_remaining -= 1
            return bool(self._reported_is_playing)
        self._reported_is_playing = bool(self._actual_is_playing)
        return bool(self._actual_is_playing)

    @is_playing.setter
    def is_playing(self, value: bool) -> None:
        state = bool(value)
        self._actual_is_playing = state
        self._reported_is_playing = state
        self._stale_reads_remaining = 0

    def start_playing(self) -> None:
        self._actual_is_playing = True
        self._stale_reads_remaining = 1

    def continue_playing(self) -> None:
        self._actual_is_playing = True
        self._stale_reads_remaining = 1

    def stop_playing(self) -> None:
        self._actual_is_playing = False
        self._stale_reads_remaining = 1


@dataclass(slots=True)
class _Scene:
    name: str
    fired: bool = False
    color_index: int = 0
    tempo: float = 120.0
    tempo_enabled: bool = False
    time_signature_numerator: int = 4
    time_signature_denominator: int = 4
    time_signature_enabled: bool = False

    def fire(self) -> None:
        self.fired = True


class _ApplicationView:
    def __init__(self) -> None:
        self.focused_views: list[str] = []

    def focus_view(self, view_name: str) -> None:
        self.focused_views.append(str(view_name))


class _Application:
    def __init__(self, song: _Song) -> None:
        self.browser = _Browser(song)
        self.view = _ApplicationView()


class _SurfaceStub:
    def __init__(self) -> None:
        self._song_obj = _Song()
        self._app = _Application(self._song_obj)

    def song(self) -> _Song:
        return self._song_obj

    def application(self) -> _Application:
        return self._app


class _EventuallyConsistentSurfaceStub(_SurfaceStub):
    def __init__(self) -> None:
        self._song_obj = _EventuallyConsistentSong()
        self._app = _Application(self._song_obj)


class _ProxyIdentitySurfaceStub(_SurfaceStub):
    def __init__(self) -> None:
        self._song_obj = _ProxyIdentitySong()
        self._app = _Application(self._song_obj)


class _NestedProxyIdentitySong(_ProxyIdentitySong):
    @property
    def tracks(self) -> list[_NestedProxyTrackProxy]:
        return [_NestedProxyTrackProxy(track) for track in self._stable_tracks]

    @tracks.setter
    def tracks(self, value: list[_Track]) -> None:
        self._stable_tracks = list(value)


class _NestedProxyIdentitySurfaceStub(_SurfaceStub):
    def __init__(self) -> None:
        self._song_obj = _NestedProxyIdentitySong()
        self._app = _Application(self._song_obj)


class _OpaqueProxyIdentitySong(_ProxyIdentitySong):
    @property
    def tracks(self) -> list[_OpaqueTrackProxy]:
        return [_OpaqueTrackProxy(track) for track in self._stable_tracks]

    @tracks.setter
    def tracks(self, value: list[_Track]) -> None:
        self._stable_tracks = list(value)


class _OpaqueProxyIdentitySurfaceStub(_SurfaceStub):
    def __init__(self) -> None:
        self._song_obj = _OpaqueProxyIdentitySong()
        self._app = _Application(self._song_obj)


class _ProxyIdentityDeleteGuardSurfaceStub(_SurfaceStub):
    def __init__(self) -> None:
        self._song_obj = _ProxyIdentityDeleteGuardSong()
        self._app = _Application(self._song_obj)


@pytest.fixture(autouse=True)
def _fake_note_spec_factory(monkeypatch: pytest.MonkeyPatch) -> None:
    """Live is not importable outside Ableton; inject a fake note spec factory.

    ``_note_specification`` falls back to ``midi_note_specification_class()``
    when a backend has no ``_note_spec_factory`` set. Patching the name here
    (rather than setting an attribute on every backend instance) keeps every
    test in this module working with the extended note API without having to
    touch each of the many ``LiveBackend(...)`` construction sites.
    """
    monkeypatch.setattr(
        clip_notes_module,
        "midi_note_specification_class",
        lambda: _FakeNoteSpec,
    )


def _append_imported_source_track(song: Any, *, pitch: int, length: float = 2.0) -> None:
    new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
    source_slot = new_track.clip_slots[0]
    source_slot.create_clip(length=length)
    assert source_slot.clip is not None
    source_slot.clip.set_notes(((pitch, 0.0, 0.5, 100, False),))
    append_track = getattr(song, "append_track", None)
    if callable(append_track):
        append_track(new_track)
        return
    song.tracks.append(new_track)


def _set_audio_source_clip(
    song: Any,
    *,
    track: int,
    clip: int,
    length: float,
    file_path: str,
) -> None:
    slot = song.tracks[track].clip_slots[clip]
    slot.clip = _Clip(
        length=length,
        name=file_path.split("/")[-1],
        is_audio_clip=True,
        is_midi_clip=False,
        start_marker=0.0,
        end_marker=length,
        file_path=file_path,
    )
    slot.clip.warping = True
    # A warped 4-beat loop spanning the whole fake sample file.
    slot.clip.beat_to_sample_time = lambda beat: beat * _FAKE_SAMPLE_FRAMES / length


def _note() -> dict[str, Any]:
    return {
        "pitch": 60,
        "start_time": 0.0,
        "duration": 0.5,
        "velocity": 100,
        "mute": False,
    }


def _synth_parameters_for(synth_type: str) -> list[_Parameter]:
    if synth_type == "wavetable":
        return [
            _Parameter("Flt 1 Freq", 0.5, min=0.0, max=1.0),
            _Parameter("Flt 1 Res", 0.2, min=0.0, max=1.0),
            _Parameter("Amp Attack", 0.1, min=0.0, max=1.0),
            _Parameter("Amp Decay", 0.2, min=0.0, max=1.0),
            _Parameter("Amp Sustain", 0.8, min=0.0, max=1.0),
            _Parameter("Amp Release", 0.3, min=0.0, max=1.0),
            _Parameter("Osc 1 Pos", 0.4, min=0.0, max=1.0),
            _Parameter("Osc 2 Pos", 0.6, min=0.0, max=1.0),
            _Parameter("Unison Amount", 0.2, min=0.0, max=1.0),
        ]
    if synth_type == "drift":
        return [
            _Parameter("LP Freq", 0.5, min=0.0, max=1.0),
            _Parameter("LP Res", 0.2, min=0.0, max=1.0),
            _Parameter("Env 1 Attack", 0.1, min=0.0, max=1.0),
            _Parameter("Env 1 Decay", 0.2, min=0.0, max=1.0),
            _Parameter("Env 1 Sustain", 0.8, min=0.0, max=1.0),
            _Parameter("Env 1 Release", 0.3, min=0.0, max=1.0),
            _Parameter("Osc 1 Shape", 3.0, min=0.0, max=7.0, is_quantized=True),
            _Parameter("Osc 2 Wave", 2.0, min=0.0, max=7.0, is_quantized=True),
            _Parameter("Drift", 0.35, min=0.0, max=1.0),
        ]
    if synth_type == "meld":
        return [
            _Parameter("A Filter Freq", 0.5, min=0.0, max=1.0),
            _Parameter("A Filter Q", 0.2, min=0.0, max=1.0),
            _Parameter("A Amp Attack", 0.1, min=0.0, max=1.0),
            _Parameter("A Amp Decay", 0.2, min=0.0, max=1.0),
            _Parameter("A Amp Sustain", 0.8, min=0.0, max=1.0),
            _Parameter("A Amp Release", 0.3, min=0.0, max=1.0),
            _Parameter("B Volume", 0.5, min=0.0, max=1.0),
            _Parameter("A Osc Tone", 0.3, min=0.0, max=1.0),
            _Parameter("Voice Spread", 0.25, min=0.0, max=1.0),
        ]
    raise AssertionError(f"unsupported synth_type for tests: {synth_type}")


def _set_track_device_to_synth(
    surface: _SurfaceStub, *, track: int, device: int, synth_type: str
) -> None:
    target_track = surface.song().tracks[track]
    synth_name = synth_type.capitalize()
    synth_device = _Device(
        name=synth_name,
        class_name=synth_name,
        parameters=_synth_parameters_for(synth_type),
        class_display_name=synth_name,
    )
    target_track.devices[device] = synth_device


def _effect_parameters_for(effect_type: str) -> list[_Parameter]:
    """Build one stub parameter per catalogued key, named as Live names it.

    The wrapper requires every catalogued key to resolve, so the stub has to
    cover the whole catalog rather than a hand-picked subset.
    """
    aliases = standard_parameter_alias_map(effect_type)
    return [_Parameter(names[0], 0.5, min=0.0, max=1.0) for names in aliases.values()]


def _set_track_device_to_effect(
    surface: _SurfaceStub, *, track: int, device: int, effect_type: str
) -> None:
    target_track = surface.song().tracks[track]
    effect_name_map = {
        "eq8": "EQ Eight",
        "limiter": "Limiter",
        "compressor": "Compressor",
        "auto_filter": "Auto Filter",
        "reverb": "Reverb",
        "utility": "Utility",
    }
    effect_name = effect_name_map[effect_type]
    effect_device = _Device(
        name=effect_name,
        class_name=effect_name,
        parameters=_effect_parameters_for(effect_type),
        class_display_name=effect_name,
    )
    target_track.devices[device] = effect_device


def test_live_backend_ping_info_reports_api_support_matrix() -> None:
    backend = LiveBackend(_SurfaceStub())

    result = backend.ping_info()

    assert result["protocol_version"] == 3
    assert "remote_script_version" in result
    assert result["api_support"] == {
        "song_new_supported": False,
        "song_save_supported": False,
        "song_export_audio_supported": False,
        "arrangement_record_start_supported": False,
        "arrangement_record_stop_supported": False,
        "arrangement_record_supported": False,
    }


def test_live_backend_ping_info_reports_api_support_true_when_available() -> None:
    surface = _SurfaceStub()
    app = surface.application()
    song = surface.song()
    app.new_live_set = lambda: None
    app.save_live_set = lambda _path: None
    app.export_audio = lambda _path: None
    song.record_mode = False
    backend = LiveBackend(surface)

    result = backend.ping_info()

    assert result["api_support"] == {
        "song_new_supported": True,
        "song_save_supported": True,
        "song_export_audio_supported": True,
        "arrangement_record_start_supported": True,
        "arrangement_record_stop_supported": True,
        "arrangement_record_supported": True,
    }


def test_live_backend_transport_and_tempo() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.transport_play()["is_playing"] is True
    assert backend.transport_tempo_set(128.0)["tempo"] == 128.0
    assert backend.transport_tempo_get()["tempo"] == 128.0
    assert backend.stop_playback()["is_playing"] is False


class _CuePoint:
    def __init__(self, time: float, name: str = "") -> None:
        self.time = time
        self.name = name


def _song_with_cues(*cues: _CuePoint) -> _Song:
    song = _Song()
    song.cue_points = list(cues)

    def set_or_delete_cue() -> None:
        existing = [cue for cue in song.cue_points if cue.time == song.current_song_time]
        if existing:
            song.cue_points.remove(existing[0])
        else:
            song.cue_points.append(_CuePoint(song.current_song_time))

    song.set_or_delete_cue = set_or_delete_cue
    return song


def _run(steps: Any) -> Any:
    """Drive a multi-tick backend command to completion, as the control surface does."""
    while True:
        try:
            next(steps)
        except StopIteration as stop:
            return stop.value


def _locator_backend(*cues: _CuePoint) -> tuple[LiveBackend, _Song]:
    surface = _SurfaceStub()
    song = _song_with_cues(*cues)
    surface.song = lambda: song
    return LiveBackend(surface), song


def test_live_backend_locator_add_past_song_length_is_invalid_argument() -> None:
    backend, song = _locator_backend()

    class _Limited(type(song)):
        @property
        def current_song_time(self) -> float:
            return 0.0

        @current_song_time.setter
        def current_song_time(self, value: float) -> None:
            if value > 100:
                raise RuntimeError("Cannot set the Songtime behind the Songlength")

    song.__class__ = _Limited

    with pytest.raises(CommandError) as exc_info:
        _run(backend.locator_add(1000.0, "Late"))

    assert exc_info.value.code == RemoteErrorCode.INVALID_ARGUMENT
    assert "song_length" in exc_info.value.hint
    assert song.cue_points == []


def test_live_backend_locator_add_list_sorted_and_restores_playhead() -> None:
    backend, song = _locator_backend(_CuePoint(16.0, "Chorus"))
    song.current_song_time = 4.0

    added = _run(backend.locator_add(8.0, "Verse"))

    assert added == {"index": 0, "name": "Verse", "time": 8.0}
    assert song.current_song_time == 4.0
    assert backend.locators_list()["locators"] == [
        {"index": 0, "name": "Verse", "time": 8.0},
        {"index": 1, "name": "Chorus", "time": 16.0},
    ]


def test_live_backend_locator_add_renames_instead_of_toggling_off() -> None:
    backend, song = _locator_backend(_CuePoint(8.0, "Verse"))

    result = _run(backend.locator_add(8.0, "Drop"))

    assert result == {"index": 0, "name": "Drop", "time": 8.0}
    assert len(song.cue_points) == 1


def test_live_backend_locator_delete_removes_and_restores_playhead() -> None:
    backend, song = _locator_backend(_CuePoint(0.0, "Verse"), _CuePoint(16.0, "Chorus"))
    song.current_song_time = 4.0

    result = _run(backend.locator_delete(1))

    assert result == {"index": 1, "name": "Chorus", "time": 16.0, "deleted": True}
    assert [cue.name for cue in song.cue_points] == ["Verse"]
    assert song.current_song_time == 4.0


def test_live_backend_locator_delete_out_of_range_is_explicit() -> None:
    backend, song = _locator_backend(_CuePoint(0.0, "Verse"))

    with pytest.raises(CommandError) as exc_info:
        _run(backend.locator_delete(1))

    assert exc_info.value.code == RemoteErrorCode.INVALID_ARGUMENT
    assert "out of range" in exc_info.value.message
    assert len(song.cue_points) == 1


def test_live_backend_locators_not_supported_without_cue_api() -> None:
    with pytest.raises(CommandError) as exc_info:
        LiveBackend(_SurfaceStub()).locators_list()

    assert exc_info.value.details["reason"] == "not_supported_by_live_api"


def test_live_backend_tap_tempo_metronome_and_capture() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.tap_tempo()["tempo"] == 132.0
    assert backend.metronome_get()["enabled"] is False
    assert backend.metronome_set(True)["enabled"] is True
    assert backend.metronome_get()["enabled"] is True
    assert backend.capture_and_insert_scene()["scene_count"] == 3


def test_live_backend_transport_waits_for_committed_state() -> None:
    backend = LiveBackend(_EventuallyConsistentSurfaceStub())

    assert _run(backend.transport_play())["is_playing"] is True
    assert _run(backend.transport_stop())["is_playing"] is False


def test_live_backend_transport_play_resumes_with_continue_playing() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    assert backend.transport_play()["is_playing"] is True
    assert surface._song_obj.playback_calls == ["continue_playing"]


def test_live_backend_transport_toggle_resumes_with_continue_playing() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    assert backend.transport_toggle()["is_playing"] is True
    assert surface._song_obj.playback_calls == ["continue_playing"]


def test_live_backend_transport_position_get_set_and_rewind() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.transport_position_get() == {"current_time": 4.0, "beat_position": 4.0}
    assert backend.transport_position_set(32.0) == {"current_time": 32.0, "beat_position": 32.0}
    assert backend.transport_rewind() == {"current_time": 0.0, "beat_position": 0.0}


def test_live_backend_track_volume_set() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.track_volume_set(0, 0.5) == {"track": 0, "volume": 0.5}
    assert backend.track_volume_get(0) == {"track": 0, "volume": 0.5}


def test_live_backend_session_and_track_info() -> None:
    backend = LiveBackend(_SurfaceStub())

    session = backend.get_session_info()
    assert session["track_count"] == 2

    track_info = backend.get_track_info(0)
    assert track_info["index"] == 0
    assert track_info["name"] == "Track 1"
    assert len(track_info["clip_slots"]) == 2


def test_live_backend_session_snapshot() -> None:
    backend = LiveBackend(_SurfaceStub())

    snapshot = backend.session_snapshot()
    assert snapshot["song_info"]["tempo"] == 120.0
    assert snapshot["session_info"]["track_count"] == 2
    assert snapshot["tracks_list"]["tracks"][0]["index"] == 0
    assert snapshot["scenes_list"]["scenes"][0]["index"] == 0
    assert snapshot["tracks_detail"][0] == {"index": 0, "devices": ["Utility"], "clips": []}
    assert snapshot["selection"] == {
        "track": {"kind": "track", "index": 0, "name": "Track 1"},
        "scene": 0,
        "device": None,
    }
    assert snapshot["set"] == {"name": None, "file_path": None}

    backend.create_clip(0, 1, 4.0)
    detail = backend.session_snapshot()["tracks_detail"][0]
    assert detail["clips"] == [{"index": 1, "name": "Clip"}]


def test_live_backend_track_creation_and_rename() -> None:
    backend = LiveBackend(_SurfaceStub())

    midi = backend.create_midi_track(-1)
    audio = backend.create_audio_track(1)
    renamed = backend.set_track_name(0, "Lead")

    assert midi["kind"] == "midi"
    assert audio["kind"] == "audio"
    assert renamed == {"track": 0, "name": "Lead"}


def test_live_backend_clip_lifecycle() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.create_clip(0, 0, 4.0)["length"] == 4.0
    assert backend.add_notes_to_clip(0, 0, [_note()]) == {"track": 0, "clip": 0, "note_count": 1}
    assert backend.set_clip_name(0, 0, "Hook") == {"track": 0, "clip": 0, "name": "Hook"}
    assert backend.fire_clip(0, 0) == {"track": 0, "clip": 0, "fired": True}
    assert backend.stop_clip(0, 0) == {"track": 0, "clip": 0, "stopped": True}


def test_live_backend_clip_active_toggle_is_non_destructive() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])

    assert backend.clip_active_get(0, 0) == {"track": 0, "clip": 0, "active": True}
    assert backend.clip_active_set(0, 0, False) == {"track": 0, "clip": 0, "active": False}
    assert backend.get_clip_notes(0, 0, None, None, None)["note_count"] == 1
    assert backend.clip_active_set(0, 0, True) == {"track": 0, "clip": 0, "active": True}
    assert backend.get_clip_notes(0, 0, None, None, None)["note_count"] == 1


def test_live_backend_deletes_a_session_clip_and_a_scene() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    assert backend.clip_delete(0, 0) == {"track": 0, "clip": 0, "deleted": True}
    with pytest.raises(CommandError):
        backend.clip_delete(0, 0)

    count = len(backend.scenes_list()["scenes"])
    assert backend.scenes_delete(0)["scene_count"] == count - 1
    for _ in range(count - 2):
        backend.scenes_delete(0)
    with pytest.raises(CommandError) as last_exc:
        backend.scenes_delete(0)
    assert last_exc.value.code == "INVALID_ARGUMENT"


def test_live_backend_clip_color_round_trip() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)

    assert backend.clip_color_get(0, 0)["color"] == 0
    assert backend.clip_color_set(0, 0, 0x00FF0000)["color"] == 0x00FF0000
    assert backend.clip_color_get(0, 0)["color"] == 0x00FF0000


def test_live_backend_browser_and_loading_operations() -> None:
    backend = LiveBackend(_SurfaceStub())

    tree = backend.get_browser_tree("all")
    assert "categories" in tree

    items = backend.get_browser_items_at_path("drums/Kits")
    assert items["path"] == "drums/Kits"
    assert items["items"]

    item = backend.get_browser_item(uri="inst:synth", path=None)
    assert item["found"] is True

    load = backend.load_instrument_or_effect(0, uri="inst:synth", path=None)
    assert load["loaded"] is True

    kit_load = backend.load_drum_kit(
        0,
        "rack:drums",
        kit_uri="kit:acoustic",
        kit_path=None,
    )
    assert kit_load["loaded"] is True


def test_live_backend_browser_items_supports_pagination() -> None:
    backend = LiveBackend(_SurfaceStub())

    result = backend.get_browser_items("drums/Kits", "loadable", limit=1, offset=0)
    assert result["item_type"] == "loadable"
    assert result["limit"] == 1
    assert result["offset"] == 0
    assert result["returned"] == 1
    assert result["total_matches"] >= 1
    assert "duration_ms" in result


def test_live_backend_browser_uri_lookup_accepts_stringable_uri_objects() -> None:
    surface = _SurfaceStub()
    surface.application().browser.instruments.children[0].uri = _UriValue("inst:synth")
    backend = LiveBackend(surface)

    item = backend.get_browser_item(uri="inst:synth", path=None)
    assert item["found"] is True
    load = backend.load_instrument_or_effect(0, uri="inst:synth", path=None)
    assert load["loaded"] is True


def test_live_backend_load_keeps_the_set_tempo() -> None:
    surface = _SurfaceStub()
    surface.application().browser.instruments.children[0].uri = "inst:synth"
    backend = LiveBackend(surface)
    assert (
        backend.load_instrument_or_effect(0, uri="inst:synth", path=None)["tempo_restored"] is False
    )

    browser = surface.application().browser
    load_item = browser.load_item

    def load_and_change_tempo(item: object) -> None:
        load_item(item)
        surface.song().tempo = 75.0

    browser.load_item = load_and_change_tempo
    assert (
        backend.load_instrument_or_effect(0, uri="inst:synth", path=None)["tempo_restored"] is True
    )
    assert surface.song().tempo == 120.0


def test_live_backend_load_restores_the_tempo_when_it_fails() -> None:
    surface = _SurfaceStub()
    surface.application().browser.instruments.children[0].uri = "inst:synth"
    backend = LiveBackend(surface)
    browser = surface.application().browser
    load_item = browser.load_item

    def load_then_fail(item: object) -> None:
        load_item(item)
        surface.song().tempo = 75.0
        raise RuntimeError("load blew up")

    browser.load_item = load_then_fail
    with pytest.raises(RuntimeError):
        backend.load_instrument_or_effect(0, uri="inst:synth", path=None)
    assert surface.song().tempo == 120.0


def test_live_backend_browser_uri_lookup_normalizes_percent_encoding() -> None:
    surface = _SurfaceStub()
    surface.application().browser.instruments.children[0].uri = "query:Synths#Drift%20Lead"
    backend = LiveBackend(surface)

    item = backend.get_browser_item(uri="query:Synths#Drift Lead", path=None)
    assert item["found"] is True
    load = backend.load_instrument_or_effect(0, uri="query:Synths#Drift Lead", path=None)
    assert load["loaded"] is True


def test_live_backend_browser_uri_lookup_normalizes_nested_percent_encoding() -> None:
    surface = _SurfaceStub()
    surface.application().browser.instruments.children[
        0
    ].uri = "query:LivePacks#www.ableton.com/272:Drum%2520Racks:Fuji%2520Kit.adg"
    backend = LiveBackend(surface)

    resolved_uri = "query:LivePacks#www.ableton.com/272:Drum%20Racks:Fuji%20Kit.adg"
    item = backend.get_browser_item(uri=resolved_uri, path=None)
    assert item["found"] is True
    load = backend.load_instrument_or_effect(0, uri=resolved_uri, path=None)
    assert load["loaded"] is True


def test_live_backend_browser_unknown_uri_is_deterministic_without_fallback() -> None:
    backend = LiveBackend(_SurfaceStub())
    uri = "query:Synths#Missing-Device"

    item = backend.get_browser_item(uri=uri, path=None)
    assert item == {"uri": uri, "path": None, "found": False}

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(0, uri=uri, path=None)
    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_browser_search_matches_query_and_order() -> None:
    backend = LiveBackend(_SurfaceStub())

    result = backend.search_browser_items(
        query="kit",
        path=None,
        item_type="loadable",
        limit=50,
        offset=0,
        exact=False,
        case_sensitive=False,
    )

    assert result["query"] == "kit"
    assert result["returned"] == len(result["items"])
    assert result["total_matches"] >= result["returned"] >= 1
    names = [item["name"] for item in result["items"]]
    assert "Acoustic Kit" in names


def test_live_backend_browser_search_exact_and_case_sensitive() -> None:
    backend = LiveBackend(_SurfaceStub())

    lower = backend.search_browser_items(
        query="synth",
        path=None,
        item_type="loadable",
        limit=50,
        offset=0,
        exact=True,
        case_sensitive=True,
    )
    exact = backend.search_browser_items(
        query="Synth",
        path=None,
        item_type="loadable",
        limit=50,
        offset=0,
        exact=True,
        case_sensitive=True,
    )

    assert lower["returned"] == 0
    assert exact["returned"] == 1
    assert exact["items"][0]["name"] == "Synth"


def test_live_backend_browser_search_supports_path_filter_item_type_and_paging() -> None:
    backend = LiveBackend(_SurfaceStub())

    folder_only = backend.search_browser_items(
        query="kit",
        path="drums",
        item_type="folder",
        limit=50,
        offset=0,
        exact=False,
        case_sensitive=False,
    )
    loadable = backend.search_browser_items(
        query="kit",
        path="drums",
        item_type="loadable",
        limit=1,
        offset=0,
        exact=False,
        case_sensitive=False,
    )
    page_2 = backend.search_browser_items(
        query="kit",
        path="drums",
        item_type="loadable",
        limit=1,
        offset=1,
        exact=False,
        case_sensitive=False,
    )

    assert folder_only["items"][0]["path"] == "drums/Kits"
    assert folder_only["items"][0]["is_folder"] is True
    assert loadable["returned"] == 1
    assert loadable["has_more"] is False
    assert page_2["returned"] == 0
    assert page_2["has_more"] is False
    assert isinstance(loadable["duration_ms"], float)


def test_live_backend_load_with_path_and_non_loadable_path_rejected() -> None:
    backend = LiveBackend(_SurfaceStub())

    loaded = backend.load_instrument_or_effect(0, uri=None, path="instruments/Synth")
    assert loaded["loaded"] is True

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(0, uri=None, path="drums/Kits")
    assert "not loadable" in exc_info.value.message


def test_live_backend_load_main_targets_master_track_and_rejects_other_modes() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    song = surface.song()
    master_devices = len(song.master_track.devices)
    track_count = len(song.tracks)

    loaded = backend.load_instrument_or_effect(-1, uri=None, path="instruments/Synth", main=True)
    assert loaded["track"] == -1
    assert len(song.master_track.devices) == master_devices + 1
    assert len(song.tracks) == track_count

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            -1, uri=None, path="instruments/Synth", main=True, target_track_mode="new"
        )
    assert exc_info.value.code == "INVALID_ARGUMENT"

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            -1, uri=None, path="instruments/Synth", main=True, notes_mode="replace"
        )
    assert "main track" in exc_info.value.message


def test_live_backend_load_existing_mode_targets_clip_slot_and_preserves_track_name() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
    )

    target_track = surface.song().tracks[0]
    assert loaded["loaded"] is True
    assert loaded["track"] == 0
    assert loaded["clip_slot"] == 1
    assert loaded["target_track_mode"] == "existing"
    assert loaded["track_name"] == "Track 1"
    assert loaded["track_count"] == 2
    assert target_track.name == "Track 1"
    assert target_track.clip_slots[1].has_clip is True
    # a clip-slot load only works in Session view, so the loader shows it first
    assert surface.application().view.focused_views == ["Session"]


def test_live_backend_load_existing_mode_rehomes_clip_when_live_creates_new_track() -> None:
    surface = _SurfaceStub()
    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = new_track.clip_slots[0]
        source_slot.create_clip(length=2.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
        surface.song().tracks.append(new_track)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
    )

    assert loaded["loaded"] is True
    assert loaded["track"] == 0
    assert loaded["clip_slot"] == 1
    assert loaded["track_count_delta"] == 0
    assert loaded["track_count"] == 2
    assert loaded["track_name"] == "Track 1"
    assert surface.song().tracks[0].clip_slots[1].has_clip is True
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert notes["note_count"] == 1


def test_live_backend_load_existing_mode_rehomes_clip_without_explicit_clip_slot() -> None:
    surface = _SurfaceStub()
    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = new_track.clip_slots[0]
        source_slot.create_clip(length=2.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
        surface.song().tracks.append(new_track)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=None,
        preserve_track_name=True,
    )

    assert loaded["loaded"] is True
    assert loaded["track"] == 0
    assert loaded["clip_slot"] == 0
    assert loaded["track_count_delta"] == 0
    assert loaded["track_count"] == 2
    assert loaded["track_name"] == "Track 1"
    assert surface.song().tracks[0].clip_slots[0].has_clip is True
    notes = backend.get_clip_notes(0, 0, None, None, None)
    assert notes["note_count"] == 1


@pytest.mark.parametrize(
    ("notes_mode", "expected_pitches"),
    (
        ("replace", [60]),
        ("append", [60, 72]),
    ),
)
def test_live_backend_load_existing_mode_notes_mode_imports_into_existing_clip(
    notes_mode: str,
    expected_pitches: list[int],
) -> None:
    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None
    target_slot.clip.set_notes(((72, 0.25, 0.5, 90, False),))

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = new_track.clip_slots[0]
        source_slot.create_clip(length=2.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
        surface.song().tracks.append(new_track)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
        notes_mode=notes_mode,
    )

    assert loaded["loaded"] is True
    assert loaded["track"] == 0
    assert loaded["clip_slot"] == 1
    assert loaded["track_count_delta"] == 0
    assert loaded["track_count"] == 2
    assert loaded["track_name"] == "Track 1"
    assert loaded["notes_mode"] == notes_mode
    assert loaded["notes_imported"] == 1
    assert loaded["length_imported"] is False
    assert loaded["groove_imported"] is False
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == expected_pitches


def test_live_backend_load_notes_mode_does_not_require_selected_scene_none() -> None:
    class _StrictSelectedSceneView:
        def __init__(
            self,
            *,
            selected_track: _Track,
            selected_scene: _Scene,
            highlighted_clip_slot: _ClipSlot | None,
        ) -> None:
            self.selected_track = selected_track
            self._selected_scene = selected_scene
            self.highlighted_clip_slot = highlighted_clip_slot

        @property
        def selected_scene(self) -> _Scene:
            return self._selected_scene

        @selected_scene.setter
        def selected_scene(self, value: _Scene) -> None:
            if value is None:
                raise TypeError("selected_scene cannot be None")
            self._selected_scene = value

    surface = _SurfaceStub()
    song = surface.song()
    song.view = _StrictSelectedSceneView(
        selected_track=song.tracks[0],
        selected_scene=song.scenes[0],
        highlighted_clip_slot=song.tracks[0].clip_slots[0],
    )
    target_slot = song.tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None
    target_slot.clip.set_notes(((72, 0.25, 0.5, 90, False),))

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = new_track.clip_slots[0]
        source_slot.create_clip(length=2.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
        surface.song().tracks.append(new_track)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
        notes_mode="replace",
    )

    assert loaded["loaded"] is True
    assert loaded["track_count_delta"] == 0
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == [60]


def test_live_backend_load_existing_mode_notes_mode_imports_length_and_groove() -> None:
    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None
    target_slot.clip.set_notes(((72, 0.25, 0.5, 90, False),))
    target_slot.clip.groove = "groove:old"
    target_slot.clip.groove_amount = 0.1

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = new_track.clip_slots[0]
        source_slot.create_clip(length=8.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
        source_slot.clip.groove = "groove:hip-hop-boom-bap-16ths-90"
        source_slot.clip.groove_amount = 0.7
        source_slot.clip._ableton_cli_groove_uri = "groove:hip-hop-boom-bap-16ths-90"  # noqa: SLF001
        source_slot.clip._ableton_cli_groove_path = (  # noqa: SLF001
            "grooves/Hip Hop Boom Bap 16ths 90 bpm.agr"
        )
        source_slot.clip._ableton_cli_groove_name = "Hip Hop Boom Bap 16ths 90 bpm.agr"  # noqa: SLF001
        surface.song().tracks.append(new_track)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
        notes_mode="replace",
        import_length=True,
        import_groove=True,
    )

    assert loaded["loaded"] is True
    assert loaded["track_count_delta"] == 0
    assert loaded["notes_imported"] == 1
    assert loaded["length_imported"] is True
    assert loaded["groove_imported"] is True

    destination_slot = surface.song().tracks[0].clip_slots[1]
    assert destination_slot.has_clip is True
    destination_clip = destination_slot.clip
    assert destination_clip is not None
    assert destination_clip.length == 8.0
    groove = backend.clip_groove_get(0, 1)
    assert groove["groove_uri"] == "groove:hip-hop-boom-bap-16ths-90"
    assert groove["groove_path"] == "grooves/Hip Hop Boom Bap 16ths 90 bpm.agr"
    assert groove["groove_name"] == "Hip Hop Boom Bap 16ths 90 bpm.agr"


def test_live_backend_load_existing_mode_notes_mode_ignores_read_only_target_properties() -> None:
    class _ReadOnlyImportTargetClip(_Clip):
        _blocked_attrs = {
            "name",
            "length",
            "groove",
            "groove_assignment",
            "groove_amount",
            "groove_amount_value",
            "_ableton_cli_groove_uri",
            "_ableton_cli_groove_path",
            "_ableton_cli_groove_name",
        }

        def __init__(self, length: float, name: str = "") -> None:
            object.__setattr__(self, "_allow_blocked_assignment", True)
            super().__init__(length=length, name=name)
            object.__setattr__(self, "_allow_blocked_assignment", False)

        def __setattr__(self, name: str, value: Any) -> None:
            if name in self._blocked_attrs and not bool(
                getattr(self, "_allow_blocked_assignment", False)
            ):
                raise AttributeError("property of 'Clip' object has no setter")
            super().__setattr__(name, value)

    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    target_slot.clip = _ReadOnlyImportTargetClip(length=2.0)
    assert target_slot.clip is not None
    target_slot.clip.set_notes(((72, 0.25, 0.5, 90, False),))

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        new_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = new_track.clip_slots[0]
        source_slot.create_clip(length=8.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
        source_slot.clip.groove = "groove:hip-hop-boom-bap-16ths-90"
        source_slot.clip.groove_amount = 0.7
        source_slot.clip._ableton_cli_groove_uri = "groove:hip-hop-boom-bap-16ths-90"  # noqa: SLF001
        source_slot.clip._ableton_cli_groove_path = (  # noqa: SLF001
            "grooves/Hip Hop Boom Bap 16ths 90 bpm.agr"
        )
        source_slot.clip._ableton_cli_groove_name = "Hip Hop Boom Bap 16ths 90 bpm.agr"  # noqa: SLF001
        surface.song().tracks.append(new_track)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
        notes_mode="replace",
        import_length=True,
        import_groove=True,
    )

    assert loaded["loaded"] is True
    assert loaded["track_count_delta"] == 0
    assert loaded["notes_imported"] == 1
    assert loaded["length_imported"] is False
    assert loaded["groove_imported"] is False

    destination_slot = surface.song().tracks[0].clip_slots[1]
    destination_clip = destination_slot.clip
    assert destination_clip is not None
    assert destination_clip.length == 2.0
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == [60]


def test_live_backend_load_notes_mode_accepts_delayed_source_track_creation() -> None:
    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_with_delayed_source_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return

        def _worker() -> None:
            time.sleep(0.03)
            new_track = _Track(name="Delayed Imported", has_audio_input=False, has_midi_input=True)
            source_slot = new_track.clip_slots[0]
            source_slot.create_clip(length=2.0)
            assert source_slot.clip is not None
            source_slot.clip.set_notes(((66, 0.0, 0.5, 100, False),))
            surface.song().tracks.append(new_track)

        threading.Thread(target=_worker, daemon=True).start()

    browser.load_item = _load_item_with_delayed_source_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
        notes_mode="replace",
    )

    assert loaded["loaded"] is True
    assert loaded["track_count_delta"] == 0
    assert len(surface.song().tracks) == 2
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == [66]


def test_live_backend_load_notes_mode_proxy_identity_preserves_existing_tracks() -> None:
    surface = _ProxyIdentitySurfaceStub()
    song = surface.song()
    target_slot = song.tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None
    target_slot.clip.set_notes(((72, 0.25, 0.5, 90, False),))

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        _append_imported_source_track(song, pitch=60)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
        notes_mode="replace",
    )

    assert loaded["loaded"] is True
    assert loaded["track_count"] == 2
    assert loaded["track_count_delta"] == 0
    assert len(song.tracks) == 2
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == [60]


def test_live_backend_load_rehome_proxy_identity_preserves_existing_tracks() -> None:
    surface = _ProxyIdentitySurfaceStub()
    song = surface.song()
    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        _append_imported_source_track(song, pitch=67)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=True,
    )

    assert loaded["loaded"] is True
    assert loaded["track_count"] == 2
    assert loaded["track_count_delta"] == 0
    assert len(song.tracks) == 2
    assert song.tracks[0].name == "Track 1"
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == [67]


def test_live_backend_load_rehome_delete_guard_does_not_delete_existing_tracks() -> None:
    surface = _ProxyIdentityDeleteGuardSurfaceStub()
    song = surface.song()
    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        _append_imported_source_track(song, pitch=69)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=False,
    )

    assert loaded["loaded"] is True
    assert loaded["track_count"] == 2
    assert loaded["track_count_delta"] == 0
    assert len(song.tracks) == 2
    assert song.delete_calls
    assert all(track_index >= 2 for track_index in song.delete_calls)


def test_live_backend_load_notes_mode_rejects_ambiguous_source_tracks_and_cleans_up() -> None:
    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_with_two_source_tracks(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        for index in range(2):
            new_track = _Track(
                name=f"Imported Clip {index}",
                has_audio_input=False,
                has_midi_input=True,
            )
            source_slot = new_track.clip_slots[0]
            source_slot.create_clip(length=2.0)
            assert source_slot.clip is not None
            source_slot.clip.set_notes(((60 + index, 0.0, 0.5, 100, False),))
            surface.song().tracks.append(new_track)

    browser.load_item = _load_item_with_two_source_tracks  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="existing",
            clip_slot=1,
            preserve_track_name=False,
            notes_mode="replace",
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert "deterministic source track" in exc_info.value.message
    assert isinstance(exc_info.value.details, dict)
    assert len(surface.song().tracks) == 2


def test_live_backend_load_notes_mode_accepts_single_clip_track_among_created_tracks() -> None:
    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_with_mixed_created_tracks(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return

        utility_track = _Track(name="Utility Track", has_audio_input=False, has_midi_input=True)
        source_track = _Track(name="Imported Clip", has_audio_input=False, has_midi_input=True)
        source_slot = source_track.clip_slots[0]
        source_slot.create_clip(length=2.0)
        assert source_slot.clip is not None
        source_slot.clip.set_notes(((64, 0.0, 0.5, 100, False),))

        surface.song().tracks.append(utility_track)
        surface.song().tracks.append(source_track)

    browser.load_item = _load_item_with_mixed_created_tracks  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=1,
        preserve_track_name=False,
        notes_mode="replace",
    )

    assert loaded["loaded"] is True
    assert loaded["track_count_delta"] == 0
    assert len(surface.song().tracks) == 2
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert sorted(note["pitch"] for note in notes["notes"]) == [64]


def test_live_backend_load_notes_mode_cleans_up_tracks_when_load_raises() -> None:
    surface = _SurfaceStub()
    target_slot = surface.song().tracks[0].clip_slots[1]
    target_slot.create_clip(length=2.0)
    assert target_slot.clip is not None

    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_raises_after_side_effect(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        leaked_track = _Track(name="Leaked Track", has_audio_input=False, has_midi_input=True)
        surface.song().tracks.append(leaked_track)
        raise RuntimeError("simulated browser failure")

    browser.load_item = _load_item_raises_after_side_effect  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    with pytest.raises(RuntimeError):
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="existing",
            clip_slot=1,
            preserve_track_name=False,
            notes_mode="replace",
        )

    assert len(surface.song().tracks) == 2


def test_live_backend_load_existing_mode_rehome_rejects_ambiguous_tracks_and_cleans_up() -> None:
    surface = _SurfaceStub()
    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_with_ambiguous_rehome_tracks(item: _BrowserItem) -> None:
        uri = str(getattr(item, "uri", ""))
        if uri != "clip:bass-loop-alc":
            original_load_item(item)
            return
        for index in range(2):
            new_track = _Track(
                name=f"Ambiguous Rehome {index}",
                has_audio_input=False,
                has_midi_input=True,
            )
            source_slot = new_track.clip_slots[0]
            source_slot.create_clip(length=2.0)
            assert source_slot.clip is not None
            source_slot.clip.set_notes(((70 + index, 0.0, 0.5, 100, False),))
            surface.song().tracks.append(new_track)

    browser.load_item = _load_item_with_ambiguous_rehome_tracks  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="existing",
            clip_slot=1,
            preserve_track_name=False,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert len(surface.song().tracks) == 2
    assert isinstance(exc_info.value.details, dict)


def test_live_backend_load_rejects_import_length_without_notes_mode() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="existing",
            clip_slot=1,
            preserve_track_name=False,
            import_length=True,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_load_notes_mode_requires_existing_clip() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="existing",
            clip_slot=1,
            preserve_track_name=False,
            notes_mode="replace",
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_load_existing_mode_rejects_invalid_clip_slot() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="existing",
            clip_slot=99,
            preserve_track_name=False,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"


class _TickLaggedSong(_Song):
    """Reports a play/stop only after Live ticks, like the real song.is_playing."""

    def __init__(self, lag_ticks: int) -> None:
        self._lag_ticks = lag_ticks
        self._ticks_until_update = 0
        self._target = False
        self._reported = False
        super().__init__()

    @property
    def is_playing(self) -> bool:
        return self._reported

    @is_playing.setter
    def is_playing(self, value: bool) -> None:
        self._target = self._reported = bool(value)

    def tick(self) -> None:
        if self._ticks_until_update > 0:
            self._ticks_until_update -= 1
            if self._ticks_until_update == 0:
                self._reported = self._target

    def continue_playing(self) -> None:
        self._target, self._ticks_until_update = True, self._lag_ticks

    def stop_playing(self) -> None:
        self._target, self._ticks_until_update = False, self._lag_ticks


def _tick_lagged_backend(monkeypatch, *, playing: bool, lag_ticks: int) -> tuple[LiveBackend, Any]:
    def _no_sleep(_seconds: float) -> None:
        raise AssertionError("transport must not sleep on Live's main thread")

    monkeypatch.setattr(song_transport_module.time, "sleep", _no_sleep)
    song = _TickLaggedSong(lag_ticks)
    song.is_playing = playing
    surface = _SurfaceStub()
    surface._song_obj = song
    surface._app = _Application(song)
    return LiveBackend(surface), song


def _run_ticking(steps: Any, song: Any) -> tuple[dict[str, Any], int]:
    """Drive a deferred command as the control surface does, letting Live tick in between."""
    assert inspect.isgenerator(steps)
    yields = 0
    while True:
        try:
            next(steps)
        except StopIteration as stop:
            return stop.value, yields
        yields += 1
        song.tick()


@pytest.mark.parametrize(
    ("command", "playing", "expected"),
    [
        ("transport_play", False, True),
        ("transport_stop", True, False),
        ("transport_toggle", False, True),
        ("transport_toggle", True, False),
        ("start_playback", False, True),
        ("stop_playback", True, False),
    ],
)
def test_live_backend_transport_yields_ticks_until_live_updates(
    monkeypatch, command: str, playing: bool, expected: bool
) -> None:
    backend, song = _tick_lagged_backend(monkeypatch, playing=playing, lag_ticks=3)

    result, yields = _run_ticking(getattr(backend, command)(), song)

    assert result == {"is_playing": expected}
    assert yields == 3


def test_live_backend_transport_returns_at_once_when_state_already_matches(monkeypatch) -> None:
    backend, _song = _tick_lagged_backend(monkeypatch, playing=False, lag_ticks=1)

    assert backend.transport_stop() == {"is_playing": False}


def test_live_backend_transport_wait_gives_up_after_the_wall_clock_cap(monkeypatch) -> None:
    clock = iter(float(step) * 0.25 for step in range(100))
    monkeypatch.setattr(song_transport_module.time, "monotonic", lambda: next(clock))
    backend, song = _tick_lagged_backend(monkeypatch, playing=True, lag_ticks=1000)

    result, yields = _run_ticking(backend.transport_stop(), song)

    assert result == {"is_playing": True}
    assert yields == 4


def test_live_backend_transport_wait_gives_up_after_the_tick_cap(monkeypatch) -> None:
    monkeypatch.setattr(song_transport_module.time, "monotonic", lambda: 0.0)
    backend, song = _tick_lagged_backend(monkeypatch, playing=True, lag_ticks=1000)

    result, yields = _run_ticking(backend.transport_stop(), song)

    assert result == {"is_playing": True}
    assert yields == song_transport_module._TRANSPORT_STATE_MAX_TICKS


def test_live_backend_device_parameter_set() -> None:
    backend = LiveBackend(_SurfaceStub())
    result = backend.set_device_parameter(track=0, device=0, parameter=0, value=0.33)
    assert result["track"] == 0
    assert result["device"] == 0
    assert result["parameter"] == 0
    assert result["value"] == 0.33
    assert result["track_stable_ref"].startswith("track:")
    assert result["device_stable_ref"].startswith("device:")
    assert result["parameter_stable_ref"].startswith("parameter:")


def test_live_backend_track_stable_ref_survives_proxy_identity_refresh() -> None:
    backend = LiveBackend(_ProxyIdentitySurfaceStub())

    listed = backend.tracks_list()
    stable_ref = listed["tracks"][0]["stable_ref"]

    assert backend.resolve_track_ref({"mode": "stable_ref", "stable_ref": stable_ref}) == 0
    assert backend.get_track_info(0)["stable_ref"] == stable_ref


def test_live_backend_selected_track_survives_proxy_identity_refresh() -> None:
    backend = LiveBackend(_ProxyIdentitySurfaceStub())

    assert backend.resolve_track_ref({"mode": "selected"}) == 0


def test_live_backend_track_stable_ref_survives_opaque_proxy_refresh() -> None:
    backend = LiveBackend(_OpaqueProxyIdentitySurfaceStub())

    listed = backend.tracks_list()
    stable_ref = listed["tracks"][0]["stable_ref"]

    assert backend.resolve_track_ref({"mode": "stable_ref", "stable_ref": stable_ref}) == 0
    assert backend.get_track_info(0)["stable_ref"] == stable_ref


def test_live_backend_track_stable_refs_prefer_explicit_locators_over_object_cache() -> None:
    backend = LiveBackend(_SurfaceStub())

    existing_ref = backend.tracks_list()["tracks"][0]["stable_ref"]
    new_track = _Track(name="New Track", has_audio_input=False, has_midi_input=True)
    backend.context._song().tracks.append(new_track)
    backend.context._stable_ref_by_object[("track", id(new_track))] = existing_ref

    refs = [track["stable_ref"] for track in backend.tracks_list()["tracks"]]

    assert len(refs) == len(set(refs))


def test_live_backend_device_stable_ref_survives_nested_proxy_identity_refresh() -> None:
    backend = LiveBackend(_NestedProxyIdentitySurfaceStub())

    listed = backend.get_track_info(0)
    stable_ref = listed["devices"][0]["stable_ref"]

    assert (
        backend.resolve_device_ref(
            0,
            {"mode": "stable_ref", "stable_ref": stable_ref},
        )
        == 0
    )
    assert backend.get_track_info(0)["devices"][0]["stable_ref"] == stable_ref


def test_live_backend_selected_device_survives_nested_proxy_identity_refresh() -> None:
    backend = LiveBackend(_NestedProxyIdentitySurfaceStub())

    assert backend.resolve_device_ref(0, {"mode": "selected"}) == 0


def test_live_backend_device_stable_ref_survives_opaque_proxy_refresh() -> None:
    backend = LiveBackend(_OpaqueProxyIdentitySurfaceStub())

    listed = backend.get_track_info(0)
    stable_ref = listed["devices"][0]["stable_ref"]

    assert (
        backend.resolve_device_ref(
            0,
            {"mode": "stable_ref", "stable_ref": stable_ref},
        )
        == 0
    )
    assert backend.get_track_info(0)["devices"][0]["stable_ref"] == stable_ref


def test_live_backend_parameter_stable_ref_survives_nested_proxy_identity_refresh() -> None:
    backend = LiveBackend(_NestedProxyIdentitySurfaceStub())

    listed = backend.list_effect_parameters(0, 0)
    stable_ref = listed["parameters"][0]["stable_ref"]

    assert (
        backend.resolve_parameter_ref(
            0,
            0,
            {"mode": "stable_ref", "stable_ref": stable_ref},
        )
        == 0
    )
    assert backend.list_effect_parameters(0, 0)["parameters"][0]["stable_ref"] == stable_ref


def test_live_backend_parameter_stable_ref_survives_opaque_proxy_refresh() -> None:
    backend = LiveBackend(_OpaqueProxyIdentitySurfaceStub())

    listed = backend.list_effect_parameters(0, 0)
    stable_ref = listed["parameters"][0]["stable_ref"]

    assert (
        backend.resolve_parameter_ref(
            0,
            0,
            {"mode": "stable_ref", "stable_ref": stable_ref},
        )
        == 0
    )
    assert backend.list_effect_parameters(0, 0)["parameters"][0]["stable_ref"] == stable_ref


def test_live_backend_find_synth_devices_with_filters() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_synth(surface, track=0, device=0, synth_type="wavetable")
    _set_track_device_to_synth(surface, track=1, device=0, synth_type="drift")
    backend = LiveBackend(surface)

    all_result = backend.find_synth_devices(track=None, synth_type=None)
    wavetable_only = backend.find_synth_devices(track=None, synth_type="wavetable")
    track_1_only = backend.find_synth_devices(track=1, synth_type=None)

    assert all_result["count"] == 2
    assert {item["detected_type"] for item in all_result["devices"]} == {"wavetable", "drift"}
    assert wavetable_only["count"] == 1
    assert wavetable_only["devices"][0]["detected_type"] == "wavetable"
    assert track_1_only["count"] == 1
    assert track_1_only["devices"][0]["track"] == 1


def test_live_backend_list_and_observe_synth_parameters_include_safe_metadata() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_synth(surface, track=0, device=0, synth_type="wavetable")
    backend = LiveBackend(surface)

    listed = backend.list_synth_parameters(track=0, device=0)
    observed = backend.observe_synth_parameters(track=0, device=0)

    assert listed["detected_type"] == "wavetable"
    assert listed["parameter_count"] >= 9
    assert listed["parameters"][0]["min"] == 0.0
    assert listed["parameters"][0]["max"] == 1.0
    assert listed["parameters"][0]["is_enabled"] is True
    assert listed["parameters"][0]["is_quantized"] is False
    assert observed["parameter_count"] == listed["parameter_count"]


def test_live_backend_set_synth_parameter_safe_accepts_in_range_only() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_synth(surface, track=0, device=0, synth_type="wavetable")
    backend = LiveBackend(surface)

    ok = backend.set_synth_parameter_safe(track=0, device=0, parameter=0, value=0.7)
    assert ok["before"] == 0.5
    assert ok["after"] == 0.7

    with pytest.raises(CommandError) as exc_info:
        backend.set_synth_parameter_safe(track=0, device=0, parameter=0, value=1.5)
    assert exc_info.value.code == "INVALID_ARGUMENT"


@pytest.mark.parametrize(
    ("synth_type", "key", "value"),
    (
        ("wavetable", "filter_cutoff", 0.65),
        ("drift", "drift_amount", 0.44),
        ("meld", "spread_amount", 0.33),
    ),
)
def test_live_backend_standard_synth_wrappers_keys_set_and_observe(
    synth_type: str,
    key: str,
    value: float,
) -> None:
    surface = _SurfaceStub()
    _set_track_device_to_synth(surface, track=0, device=0, synth_type=synth_type)
    backend = LiveBackend(surface)

    keys = backend.list_standard_synth_keys(synth_type)
    set_result = backend.set_standard_synth_parameter_safe(
        synth_type=synth_type,
        track=0,
        device=0,
        key=key,
        value=value,
    )
    observed = backend.observe_standard_synth_state(
        synth_type=synth_type,
        track=0,
        device=0,
    )

    assert keys["key_count"] == 9
    assert key in keys["keys"]
    assert set_result["key"] == key
    assert set_result["after"] == value
    assert observed["state"][key] == value


def test_live_backend_standard_wrapper_rejects_missing_required_key_mapping() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_synth(surface, track=0, device=0, synth_type="wavetable")
    surface.song().tracks[0].devices[0].parameters = [
        param
        for param in surface.song().tracks[0].devices[0].parameters
        if param.name != "Osc 2 Pos"
    ]
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.observe_standard_synth_state(
            synth_type="wavetable",
            track=0,
            device=0,
        )
    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_find_effect_devices_with_filters() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_effect(surface, track=0, device=0, effect_type="eq8")
    _set_track_device_to_effect(surface, track=1, device=0, effect_type="limiter")
    backend = LiveBackend(surface)

    all_result = backend.find_effect_devices(track=None, effect_type=None)
    eq8_only = backend.find_effect_devices(track=None, effect_type="eq8")
    track_1_only = backend.find_effect_devices(track=1, effect_type=None)

    assert all_result["count"] == 2
    assert {item["detected_type"] for item in all_result["devices"]} == {"eq8", "limiter"}
    assert eq8_only["count"] == 1
    assert eq8_only["devices"][0]["detected_type"] == "eq8"
    assert track_1_only["count"] == 1
    assert track_1_only["devices"][0]["track"] == 1


def test_live_backend_list_and_observe_effect_parameters_include_safe_metadata() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_effect(surface, track=0, device=0, effect_type="eq8")
    backend = LiveBackend(surface)

    listed = backend.list_effect_parameters(track=0, device=0)
    observed = backend.observe_effect_parameters(track=0, device=0)

    assert listed["detected_type"] == "eq8"
    assert listed["parameter_count"] >= 5
    assert listed["parameters"][0]["min"] == 0.0
    assert listed["parameters"][0]["max"] == 1.0
    assert listed["parameters"][0]["is_enabled"] is True
    assert listed["parameters"][0]["is_quantized"] is False
    assert observed["parameter_count"] == listed["parameter_count"]


def test_live_backend_set_effect_parameter_safe_accepts_in_range_only() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_effect(surface, track=0, device=0, effect_type="eq8")
    backend = LiveBackend(surface)

    ok = backend.set_effect_parameter_safe(track=0, device=0, parameter=0, value=0.7)
    assert ok["before"] == 0.5
    assert ok["after"] == 0.7

    with pytest.raises(CommandError) as exc_info:
        backend.set_effect_parameter_safe(track=0, device=0, parameter=0, value=1.5)
    assert exc_info.value.code == "INVALID_ARGUMENT"


@pytest.mark.parametrize(
    ("effect_type", "key", "value"),
    (
        ("eq8", "band1_freq", 0.65),
        ("limiter", "ceiling", 0.44),
        ("compressor", "ratio", 0.33),
        ("auto_filter", "lfo_rate", 0.31),
        ("reverb", "size", 0.5),
        ("utility", "width", 0.7),
    ),
)
def test_live_backend_standard_effect_wrappers_keys_set_and_observe(
    effect_type: str,
    key: str,
    value: float,
) -> None:
    surface = _SurfaceStub()
    _set_track_device_to_effect(surface, track=0, device=0, effect_type=effect_type)
    backend = LiveBackend(surface)

    keys = backend.list_standard_effect_keys(effect_type)
    set_result = backend.set_standard_effect_parameter_safe(
        effect_type=effect_type,
        track=0,
        device=0,
        key=key,
        value=value,
    )
    observed = backend.observe_standard_effect_state(
        effect_type=effect_type,
        track=0,
        device=0,
    )

    assert keys["key_count"] == len(standard_parameter_alias_map(effect_type))
    assert key in keys["keys"]
    assert set_result["key"] == key
    assert set_result["after"] == value
    assert observed["state"][key] == value


def test_live_backend_standard_effect_wrapper_rejects_missing_required_key_mapping() -> None:
    surface = _SurfaceStub()
    _set_track_device_to_effect(surface, track=0, device=0, effect_type="eq8")
    surface.song().tracks[0].devices[0].parameters = [
        param for param in surface.song().tracks[0].devices[0].parameters if param.name != "1 Q A"
    ]
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.observe_standard_effect_state(
            effect_type="eq8",
            track=0,
            device=0,
        )
    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_clip_notes_get_clear_replace_with_filters() -> None:
    backend = LiveBackend(_SurfaceStub())
    note_a = _note()
    note_b = {
        "pitch": 62,
        "start_time": 1.0,
        "duration": 0.5,
        "velocity": 110,
        "mute": False,
    }
    note_c = {
        "pitch": 60,
        "start_time": 2.0,
        "duration": 0.5,
        "velocity": 95,
        "mute": False,
    }
    replacement = {
        "pitch": 65,
        "start_time": 0.25,
        "duration": 0.5,
        "velocity": 96,
        "mute": False,
    }

    backend.create_clip(0, 1, 4.0)
    backend.add_notes_to_clip(0, 1, [note_a, note_b, note_c])

    all_notes = backend.get_clip_notes(0, 1, None, None, None)
    assert all_notes["note_count"] == 3

    pitch_60 = backend.get_clip_notes(0, 1, None, None, 60)
    assert pitch_60["note_count"] == 2

    cleared = backend.clear_clip_notes(0, 1, 1.0, 3.0, 60)
    assert cleared["cleared_count"] == 1
    remaining_pitch_60 = backend.get_clip_notes(0, 1, None, None, 60)
    assert remaining_pitch_60["note_count"] == 1

    replaced = backend.replace_clip_notes(0, 1, [replacement], 0.0, 1.0, 60)
    assert replaced["cleared_count"] == 1
    assert replaced["added_count"] == 1
    after_replace = backend.get_clip_notes(0, 1, None, None, None)
    pitches = sorted(note["pitch"] for note in after_replace["notes"])
    assert pitches == [62, 65]


def test_live_backend_clip_note_transform_commands_with_filters() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(
        0,
        0,
        [
            {
                "pitch": 60,
                "start_time": 0.12,
                "duration": 0.5,
                "velocity": 100,
                "mute": False,
            },
            {
                "pitch": 60,
                "start_time": 0.62,
                "duration": 0.5,
                "velocity": 90,
                "mute": False,
            },
            {
                "pitch": 64,
                "start_time": 1.1,
                "duration": 0.5,
                "velocity": 80,
                "mute": False,
            },
        ],
    )

    quantized = backend.clip_notes_quantize(
        0,
        0,
        grid=0.5,
        strength=1.0,
        start_time=0.0,
        end_time=1.0,
        pitch=60,
    )
    assert quantized["changed_count"] == 2

    humanized = backend.clip_notes_humanize(
        0,
        0,
        timing=0.1,
        velocity=5,
        start_time=0.0,
        end_time=1.0,
        pitch=60,
    )
    assert humanized["changed_count"] == 2

    velocity_scaled = backend.clip_notes_velocity_scale(
        0,
        0,
        scale=1.0,
        offset=10,
        start_time=0.0,
        end_time=1.0,
        pitch=60,
    )
    assert velocity_scaled["changed_count"] == 2

    transposed = backend.clip_notes_transpose(
        0,
        0,
        semitones=2,
        start_time=0.0,
        end_time=1.0,
        pitch=60,
    )
    assert transposed["changed_count"] == 2

    after = backend.get_clip_notes(0, 0, None, None, None)
    notes = sorted(after["notes"], key=lambda note: float(note["start_time"]))
    assert notes[0]["pitch"] == 62
    assert notes[0]["start_time"] == 0.1
    assert notes[0]["velocity"] == 115
    assert notes[1]["pitch"] == 62
    assert notes[1]["start_time"] == 0.4
    assert notes[1]["velocity"] == 95
    assert notes[2]["pitch"] == 64
    assert notes[2]["start_time"] == 1.1
    assert notes[2]["velocity"] == 80


def test_live_backend_clip_groove_commands() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)

    set_result = backend.clip_groove_set(0, 0, "grooves/Hip Hop Boom Bap 16ths 90 bpm.agr")
    assert set_result["has_groove"] is True
    assert set_result["groove_path"] == "grooves/Hip Hop Boom Bap 16ths 90 bpm.agr"
    assert set_result["groove_uri"] == "groove:hip-hop-boom-bap-16ths-90"

    amount_result = backend.clip_groove_amount_set(0, 0, 0.6)
    assert amount_result["has_groove"] is True
    assert amount_result["amount"] == 0.6

    current = backend.clip_groove_get(0, 0)
    assert current["has_groove"] is True
    assert current["amount"] == 0.6
    assert current["groove_name"] == "Hip Hop Boom Bap 16ths 90 bpm.agr"

    cleared = backend.clip_groove_clear(0, 0)
    assert cleared["has_groove"] is False
    assert cleared["groove_uri"] is None
    assert cleared["groove_path"] is None


class _Groove:
    def __init__(self, name: str) -> None:
        self.name = name


class _GroovePool:
    def __init__(self) -> None:
        self.grooves: list[_Groove] = []


class _Live12Clip(_Clip):
    """Live 12: clip.groove takes a Groove object and there is no per-clip groove amount."""

    def __setattr__(self, name: str, value: Any) -> None:
        if name == "groove" and not isinstance(value, _Groove) and hasattr(self, "groove"):
            raise TypeError("Python argument types did not match C++ signature")
        if name == "groove_amount" and hasattr(self, "groove"):
            return
        super().__setattr__(name, value)

    def __delattr__(self, name: str) -> None:
        if name == "groove":
            object.__setattr__(self, "groove", None)
            return
        super().__delattr__(name)

    def __getattribute__(self, name: str) -> Any:
        if name == "groove_amount":
            raise AttributeError(name)
        return super().__getattribute__(name)


def test_live_backend_clip_groove_uses_the_groove_pool_on_live_12() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    song = surface.song()
    song.groove_pool = _GroovePool()
    song.groove_amount = 1.0
    backend.create_clip(0, 0, 4.0)
    slot = song.tracks[0].clip_slots[0]
    slot.clip.__class__ = _Live12Clip
    browser = surface.application().browser
    loads: list[str] = []

    def _load_groove(item: Any) -> None:
        loads.append(str(item.uri))
        song.groove_pool.grooves.append(_Groove(str(item.name).removesuffix(".agr")))

    browser.load_item = _load_groove

    first = backend.clip_groove_set(0, 0, "groove:hip-hop-boom-bap-16ths-90")
    assert isinstance(slot.clip.groove, _Groove)
    assert first["groove_name"] == "Hip Hop Boom Bap 16ths 90 bpm.agr"
    # the second assignment reuses the pooled groove instead of loading it again
    backend.clip_groove_set(0, 0, "grooves/Hip Hop Boom Bap 16ths 90 bpm.agr")
    assert loads == ["groove:hip-hop-boom-bap-16ths-90"]
    assert len(song.groove_pool.grooves) == 1

    amount = backend.clip_groove_amount_set(0, 0, 0.4)
    assert (amount["amount"], amount["amount_scope"], song.groove_amount) == (0.4, "global", 0.4)

    # a groove changed in Live's UI is reported by its pool name
    slot.clip.groove = _Groove("MPC 16 Swing-62")
    seen = backend.clip_groove_get(0, 0)
    assert (seen["groove_name"], seen["groove_uri"]) == ("MPC 16 Swing-62", None)

    cleared = backend.clip_groove_clear(0, 0)
    assert cleared["has_groove"] is False


def test_live_backend_undo_and_redo_use_the_song_history() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    song = surface.song()
    calls: list[str] = []
    song.can_undo = True
    song.can_redo = False
    song.undo = lambda: calls.append("undo")
    song.redo = lambda: calls.append("redo")

    assert backend.song_undo() == {"undone": True}
    song.begin_undo_step = lambda: calls.append("begin")
    song.end_undo_step = lambda: calls.append("end")
    assert backend.song_undo_step("begin") == {"undo_step": "begin"}
    backend.song_undo_step("end")
    # nothing to redo: reported, not an error
    assert backend.song_redo() == {"redone": False}
    assert calls == ["undo", "begin", "end"]


def test_groove_target_uri_with_slashes_is_not_a_path() -> None:
    from remote_script.AbletonCliRemote.live_backend_parts.tracks_clips import (
        LiveBackendTracksClipsMixin as Clips,
    )

    assert Clips._looks_like_uri("query:LivePacks#www.ableton.com/0:Grooves:Swing.agr")
    assert not Clips._looks_like_uri("packs/Core Library/Grooves/Swing 16ths 52.agr")


def test_live_backend_load_drum_kit_requires_explicit_selection() -> None:
    backend = LiveBackend(_SurfaceStub())
    by_uri = backend.load_drum_kit(0, "rack:drums", kit_uri="kit:acoustic", kit_path=None)
    by_path = backend.load_drum_kit(
        0,
        "rack:drums",
        kit_uri=None,
        kit_path="drums/Kits/Acoustic Kit",
    )

    assert by_uri["kit_uri"] == "kit:acoustic"
    assert by_uri["kit_path"] == "drums/Kits/Acoustic Kit"
    assert by_path["kit_uri"] == "kit:acoustic"
    assert by_path["kit_path"] == "drums/Kits/Acoustic Kit"

    with pytest.raises(CommandError) as exc_info_none:
        backend.load_drum_kit(0, "rack:drums", kit_uri=None, kit_path=None)
    with pytest.raises(CommandError) as exc_info_both:
        backend.load_drum_kit(
            0,
            "rack:drums",
            kit_uri="kit:acoustic",
            kit_path="drums/Kits/Acoustic Kit",
        )
    assert exc_info_none.value.code == "INVALID_ARGUMENT"
    assert exc_info_both.value.code == "INVALID_ARGUMENT"


@dataclass(slots=True)
class _Live123Track(_Track):
    """A track on Live 12.3+, where Track.insert_device exists."""

    def insert_device(self, device_name: str, target_index: int = -1) -> None:
        if device_name != "Drum Rack":
            raise RuntimeError(f"unknown device {device_name!r}")
        self.devices.append(_DrumRack())  # type: ignore[arg-type]


def _live_12_3_surface() -> _SurfaceStub:
    surface = _SurfaceStub()
    song = surface.song()
    for track in song.tracks:
        track.__class__ = _Live123Track
    create_midi_track = song.create_midi_track

    def _create_live_12_3_midi_track(index: int) -> None:
        create_midi_track(index)
        song.tracks[index].__class__ = _Live123Track

    song.create_midi_track = _create_live_12_3_midi_track
    return surface


def _sample_file(tmp_path: Path) -> str:
    path = tmp_path / "source.wav"
    path.touch()
    return str(path)


def _slice_layout(drum_rack: Any) -> list[tuple[int, str, int, int]]:
    layout = []
    for chain in drum_rack.chains:
        sample = chain.devices[0].sample
        layout.append((chain.in_note, sample.file_path, sample.start_marker, sample.end_marker))
    return layout


def test_live_backend_clip_cut_to_drum_rack_creates_target_track_and_loads_slices(
    tmp_path: Path,
) -> None:
    source = _sample_file(tmp_path)
    surface = _live_12_3_surface()
    _set_audio_source_clip(
        surface.song(),
        track=1,
        clip=0,
        length=4.0,
        file_path=source,
    )
    backend = LiveBackend(surface)

    result = backend.clip_cut_to_drum_rack(
        source_track=1,
        source_clip=0,
        source_uri=None,
        source_path=None,
        source_file=None,
        source_file_duration_beats=None,
        target_track=None,
        grid=None,
        slice_count=4,
        slice_ranges=None,
        start_pad=0,
        create_trigger_clip=False,
        trigger_clip_slot=None,
    )

    assert result["created_target_track"] is True
    assert result["created_drum_rack"] is True
    assert result["assigned_count"] == 4
    drum_rack = surface.song().tracks[result["target_track"]].devices[-1]
    assert isinstance(drum_rack, _DrumRack)
    assert _slice_layout(drum_rack) == [
        (36, source, 0, 120_000),
        (37, source, 120_000, 240_000),
        (38, source, 240_000, 360_000),
        (39, source, 360_000, 479_999),
    ]
    assert result["assignments"][1] == {
        "pad": 1,
        "note": 37,
        "slice_start": 1.0,
        "slice_end": 2.0,
        "sample_start": 120_000,
        "sample_end": 240_000,
    }


def test_live_backend_clip_cut_to_drum_rack_reuses_existing_drum_rack(
    tmp_path: Path,
) -> None:
    source = _sample_file(tmp_path)
    surface = _SurfaceStub()
    rack = _DrumRack()
    surface.song().tracks[0].devices.append(rack)  # type: ignore[arg-type]
    backend = LiveBackend(surface)

    result = backend.clip_cut_to_drum_rack(
        source_track=None,
        source_clip=None,
        source_uri=None,
        source_path=None,
        source_file=source,
        source_file_duration_beats=8.0,
        target_track=0,
        grid=4.0,
        slice_count=None,
        slice_ranges=None,
        start_pad=0,
        create_trigger_clip=False,
        trigger_clip_slot=None,
    )

    assert result["created_drum_rack"] is False
    assert len(surface.song().tracks[0].devices) == 2
    assert [chain.in_note for chain in rack.chains] == [36, 37]


def test_live_backend_clip_cut_to_drum_rack_rejects_browser_source() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.clip_cut_to_drum_rack(
            source_track=None,
            source_clip=None,
            source_uri=None,
            source_path="sounds/Bass Loop.wav",
            source_file=None,
            source_file_duration_beats=None,
            target_track=0,
            grid=1.0,
            slice_count=None,
            slice_ranges=None,
            start_pad=0,
            create_trigger_clip=False,
            trigger_clip_slot=None,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_clip_cut_to_drum_rack_uses_file_slice_ranges_for_slices_and_trigger(
    tmp_path: Path,
) -> None:
    source = _sample_file(tmp_path)
    surface = _live_12_3_surface()
    backend = LiveBackend(surface)

    result = backend.clip_cut_to_drum_rack(
        source_track=None,
        source_clip=None,
        source_uri=None,
        source_path=None,
        source_file=source,
        source_file_duration_beats=8.0,
        target_track=0,
        grid=None,
        slice_count=None,
        slice_ranges=[
            {"slice_start": 1.0, "slice_end": 2.25},
            {"slice_start": 3.0, "slice_end": 5.0},
        ],
        start_pad=2,
        create_trigger_clip=True,
        trigger_clip_slot=1,
    )

    assert result["source_mode"] == "file"
    assert result["source_file"] == source
    assert result["source_file_duration_beats"] == 8.0
    assert result["range_start"] == 1.0
    assert result["range_end"] == 5.0
    drum_rack = surface.song().tracks[0].devices[-1]
    # 480,000 frames over 8 beats -> 60,000 frames per beat.
    assert _slice_layout(drum_rack) == [
        (38, source, 60_000, 135_000),
        (39, source, 180_000, 300_000),
    ]
    trigger_notes = backend.get_clip_notes(
        track=0,
        clip=1,
        start_time=None,
        end_time=None,
        pitch=None,
    )
    assert trigger_notes["notes"] == [
        {
            "note_id": 1,
            "duration": 1.25,
            "mute": False,
            "pitch": 38,
            "start_time": 0.0,
            "velocity": 100,
            "probability": 1.0,
            "velocity_deviation": 0.0,
            "release_velocity": 64,
        },
        {
            "note_id": 2,
            "duration": 2.0,
            "mute": False,
            "pitch": 39,
            "start_time": 2.0,
            "velocity": 100,
            "probability": 1.0,
            "velocity_deviation": 0.0,
            "release_velocity": 64,
        },
    ]


def test_live_backend_clip_cut_to_drum_rack_rejects_pad_overflow() -> None:
    surface = _live_12_3_surface()
    _set_audio_source_clip(
        surface.song(),
        track=1,
        clip=0,
        length=4.0,
        file_path="/tmp/Bass Loop.wav",
    )
    backend = LiveBackend(surface)
    track_count = len(surface.song().tracks)

    with pytest.raises(CommandError) as exc_info:
        backend.clip_cut_to_drum_rack(
            source_track=1,
            source_clip=0,
            source_uri=None,
            source_path=None,
            source_file=None,
            source_file_duration_beats=None,
            target_track=0,
            grid=None,
            slice_count=200,
            slice_ranges=None,
            start_pad=0,
            create_trigger_clip=False,
            trigger_clip_slot=None,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert "exceeds available drum pads" in exc_info.value.message
    assert len(surface.song().tracks) == track_count
    assert not any(isinstance(device, _DrumRack) for device in surface.song().tracks[0].devices)


def test_live_backend_clip_cut_to_drum_rack_rejects_unsupported_audio_format() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.clip_cut_to_drum_rack(
            source_track=None,
            source_clip=None,
            source_uri=None,
            source_path="sounds/Unsupported.mp3",
            source_file=None,
            source_file_duration_beats=None,
            target_track=0,
            grid=None,
            slice_count=8,
            slice_ranges=None,
            start_pad=0,
            create_trigger_clip=False,
            trigger_clip_slot=None,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_clip_cut_to_drum_rack_rejects_midi_clip_source() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)

    with pytest.raises(CommandError) as exc_info:
        backend.clip_cut_to_drum_rack(
            source_track=0,
            source_clip=0,
            source_uri=None,
            source_path=None,
            source_file=None,
            source_file_duration_beats=None,
            target_track=0,
            grid=None,
            slice_count=8,
            slice_ranges=None,
            start_pad=0,
            create_trigger_clip=False,
            trigger_clip_slot=None,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_scene_lifecycle() -> None:
    backend = LiveBackend(_SurfaceStub())

    listed = backend.scenes_list()
    assert listed["scenes"][0]["index"] == 0

    created = backend.create_scene(1)
    assert created["index"] == 1

    renamed = backend.set_scene_name(1, "Build")
    assert renamed == {"scene": 1, "name": "Build"}

    fired = backend.fire_scene(1)
    assert fired == {"scene": 1, "fired": True}


def test_live_backend_clip_duplicate() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])

    duplicated = backend.clip_duplicate(track=0, src_clip=0, dst_clip=1)
    assert duplicated == {
        "track": 0,
        "src_clip": 0,
        "dst_clip": 1,
        "duplicated": True,
        "note_count": 1,
    }
    duplicated_notes = backend.get_clip_notes(0, 1, None, None, None)
    assert duplicated_notes["note_count"] == 1

    with pytest.raises(CommandError) as missing_src:
        backend.clip_duplicate(track=1, src_clip=0, dst_clip=1)
    assert missing_src.value.code == "INVALID_ARGUMENT"

    with pytest.raises(CommandError) as occupied_dst:
        backend.clip_duplicate(track=0, src_clip=0, dst_clip=1)
    assert occupied_dst.value.code == "INVALID_ARGUMENT"


def test_live_backend_clip_duplicate_many() -> None:
    surface = _SurfaceStub()
    surface.song().tracks[0].clip_slots.append(_ClipSlot())
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])

    duplicated = backend.clip_duplicate(track=0, src_clip=0, dst_clips=[1, 2])
    assert duplicated == {
        "track": 0,
        "src_clip": 0,
        "dst_clips": [1, 2],
        "duplicated": True,
        "duplicated_count": 2,
        "note_count": 1,
    }
    duplicated_notes_1 = backend.get_clip_notes(0, 1, None, None, None)
    duplicated_notes_2 = backend.get_clip_notes(0, 2, None, None, None)
    assert duplicated_notes_1["note_count"] == 1
    assert duplicated_notes_2["note_count"] == 1


def test_live_backend_add_notes_to_clip_accepts_extended_fields_and_applies_defaults() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)

    backend.add_notes_to_clip(
        0,
        0,
        [
            {
                "pitch": 60,
                "start_time": 0.0,
                "duration": 0.5,
                "velocity": 100,
                "mute": False,
                "probability": 0.5,
                "velocity_deviation": -10.0,
                "release_velocity": 40,
            },
            {
                "pitch": 62,
                "start_time": 1.0,
                "duration": 0.5,
                "velocity": 90,
                "mute": False,
            },
        ],
    )

    notes = backend.get_clip_notes(0, 0, None, None, None)["notes"]
    by_pitch = {note["pitch"]: note for note in notes}

    with_extended = by_pitch[60]
    assert with_extended["note_id"] > 0
    assert with_extended["probability"] == 0.5
    assert with_extended["velocity_deviation"] == -10.0
    assert with_extended["release_velocity"] == 40

    with_defaults = by_pitch[62]
    assert with_defaults["note_id"] > 0
    assert with_defaults["probability"] == 1.0
    assert with_defaults["velocity_deviation"] == 0.0
    assert with_defaults["release_velocity"] == 64


def test_live_backend_add_notes_to_clip_not_supported_by_live_api() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    clip_obj = backend.context._clip_slot_at(0, 0).clip  # noqa: SLF001
    clip_obj.add_new_notes = None

    with pytest.raises(CommandError) as exc_info:
        backend.add_notes_to_clip(0, 0, [_note()])

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_update_clip_notes_partial_update() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(
        0,
        0,
        [
            {
                "pitch": 60,
                "start_time": 0.0,
                "duration": 0.5,
                "velocity": 100,
                "mute": False,
                "probability": 0.9,
            }
        ],
    )
    note_id = backend.get_clip_notes(0, 0, None, None, None)["notes"][0]["note_id"]

    result = backend.update_clip_notes(0, 0, [{"note_id": note_id, "velocity": 55}])
    assert result == {"track": 0, "clip": 0, "updated_count": 1}

    updated = backend.get_clip_notes(0, 0, None, None, None)["notes"][0]
    assert updated["velocity"] == 55
    # Untouched fields, including probability, must be preserved.
    assert updated["pitch"] == 60
    assert updated["probability"] == 0.9


def test_live_backend_update_clip_notes_rejects_unknown_note_id() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])

    with pytest.raises(CommandError) as exc_info:
        backend.update_clip_notes(0, 0, [{"note_id": 999, "velocity": 55}])

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"missing_note_ids": [999]}


def test_live_backend_update_clip_notes_not_supported_by_live_api() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])
    clip_obj = backend.context._clip_slot_at(0, 0).clip  # noqa: SLF001
    clip_obj.apply_note_modifications = None

    with pytest.raises(CommandError) as exc_info:
        backend.update_clip_notes(0, 0, [{"note_id": 1, "velocity": 55}])

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_clip_notes_transform_preserves_note_id_and_probability() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(
        0,
        0,
        [
            {
                "pitch": 60,
                "start_time": 0.12,
                "duration": 0.5,
                "velocity": 100,
                "mute": False,
                "probability": 0.4,
            }
        ],
    )
    before = backend.get_clip_notes(0, 0, None, None, None)["notes"][0]

    quantized = backend.clip_notes_quantize(
        0,
        0,
        grid=0.5,
        strength=1.0,
        start_time=None,
        end_time=None,
        pitch=None,
    )
    assert quantized["changed_count"] == 1

    after = backend.get_clip_notes(0, 0, None, None, None)["notes"][0]
    assert after["note_id"] == before["note_id"]
    assert after["probability"] == 0.4
    assert after["start_time"] == 0.0


def test_live_backend_tracks_delete_and_not_supported_error() -> None:
    backend = LiveBackend(_SurfaceStub())
    deleted = backend.tracks_delete(0)
    assert deleted == {"track": 0, "deleted": True, "track_count": 1}

    with pytest.raises(CommandError) as out_of_range:
        backend.tracks_delete(99)
    assert out_of_range.value.code == "INVALID_ARGUMENT"

    unsupported_surface = _SurfaceStub()
    unsupported_surface.song().delete_track = None
    unsupported_backend = LiveBackend(unsupported_surface)
    with pytest.raises(CommandError) as unsupported_exc:
        unsupported_backend.tracks_delete(0)
    assert unsupported_exc.value.code == "INVALID_ARGUMENT"
    assert unsupported_exc.value.details == {"reason": "not_supported_by_live_api"}


def _scene_move_surface() -> _SurfaceStub:
    surface = _SurfaceStub()
    song = surface.song()
    song.create_scene(2)
    song.create_scene(3)
    for index, scene in enumerate(song.scenes):
        scene.name = f"S{index}"
        song.tracks[0].clip_slots[index].clip = _Clip(length=4.0, name=f"c{index}")
    song.tracks[1].clip_slots[0].clip = _Clip(length=4.0, name="a0")
    song.tracks[0].clip_slots[1].has_stop_button = False
    song.scenes[1].tempo = 99.0
    song.scenes[1].tempo_enabled = True
    song.scenes[1].color_index = 7
    return surface


def _slot_names(track: _Track) -> list[str | None]:
    return [slot.clip.name if slot.clip is not None else None for slot in track.clip_slots]


def test_live_backend_scenes_move_down_copies_clips_and_scene_props() -> None:
    surface = _scene_move_surface()
    song = surface.song()
    backend = LiveBackend(surface)

    assert backend.scenes_move(from_index=1, to_index=3) == {"from": 1, "to": 3, "moved": True}

    assert [scene.name for scene in song.scenes] == ["S0", "S2", "S3", "S1"]
    assert _slot_names(song.tracks[0]) == ["c0", "c2", "c3", "c1"]
    assert _slot_names(song.tracks[1]) == ["a0", None, None, None]
    assert [slot.has_stop_button for slot in song.tracks[0].clip_slots] == [
        True,
        True,
        True,
        False,
    ]
    moved = song.scenes[3]
    assert (moved.tempo, moved.tempo_enabled, moved.color_index) == (99.0, True, 7)
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_live_backend_scenes_move_up_and_same_index() -> None:
    surface = _scene_move_surface()
    song = surface.song()
    backend = LiveBackend(surface)

    assert backend.scenes_move(from_index=3, to_index=0) == {"from": 3, "to": 0, "moved": True}
    assert [scene.name for scene in song.scenes] == ["S3", "S0", "S1", "S2"]
    assert _slot_names(song.tracks[0]) == ["c3", "c0", "c1", "c2"]
    assert _slot_names(song.tracks[1]) == [None, "a0", None, None]
    assert song.tracks[0].clip_slots[2].has_stop_button is False

    assert backend.scenes_move(from_index=2, to_index=2) == {"from": 2, "to": 2, "moved": True}
    assert [scene.name for scene in song.scenes] == ["S3", "S0", "S1", "S2"]
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_live_backend_scenes_move_errors_before_mutating() -> None:
    surface = _scene_move_surface()
    song = surface.song()
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as out_of_range:
        backend.scenes_move(from_index=0, to_index=4)
    assert out_of_range.value.code == "INVALID_ARGUMENT"

    song.tracks[0].clip_slots[0].duplicate_clip_to = None  # type: ignore[method-assign]
    with pytest.raises(CommandError) as unsupported_exc:
        backend.scenes_move(from_index=0, to_index=1)
    assert unsupported_exc.value.code == "INVALID_ARGUMENT"
    assert unsupported_exc.value.details == {"reason": "not_supported_by_live_api"}
    assert [scene.name for scene in song.scenes] == ["S0", "S1", "S2", "S3"]
    assert song.undo_steps_begun == 0


def test_live_backend_scenes_move_failure_after_insert_points_to_undo() -> None:
    surface = _scene_move_surface()
    song = surface.song()
    backend = LiveBackend(surface)

    def refuse(target: _ClipSlot) -> None:
        raise RuntimeError("track is frozen")

    song.tracks[0].clip_slots[0].duplicate_clip_to = refuse  # type: ignore[method-assign]
    with pytest.raises(CommandError) as exc:
        backend.scenes_move(from_index=0, to_index=2)

    assert exc.value.code == "INTERNAL_ERROR"
    assert "undo once" in exc.value.hint
    assert song.undo_steps_begun == song.undo_steps_ended == 1


_REPLACE_RESTORED = [
    "name",
    "color",
    "color_index",
    "gain",
    "pitch_coarse",
    "pitch_fine",
    "warping",
    "warp_mode",
    "looping",
    "loop_end",
    "loop_start",
    "end_marker",
    "start_marker",
    "launch_mode",
    "launch_quantization",
    "legato",
    "muted",
    "ram_mode",
]


def _audio_file(tmp_path: Path) -> str:
    new_file = tmp_path / "new.wav"
    new_file.write_bytes(b"RIFF")
    return str(new_file)


def test_live_backend_clip_file_replace_recreates_clip_and_restores_props(tmp_path: Path) -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    new_file = _audio_file(tmp_path)
    slot = song.tracks[1].clip_slots[0]
    old = _SessionAudioClip("/old/old.wav")
    old.name = "Old"
    old.color_index = 5
    old.gain = 0.7
    old.pitch_coarse = 3
    old.pitch_fine = 12.5
    old.warp_mode = 4
    # Past the new clip's loop end, so the ends are written first.
    old.loop_start, old.loop_end = 10.0, 12.0
    old.start_marker, old.end_marker = 9.0, 12.0
    old.launch_mode = 2
    old.legato = True
    old.muted = True
    old.has_envelopes = True
    slot.clip = old

    result = backend.clip_file_replace(1, 0, new_file)

    assert result == {
        "track": 1,
        "clip": 0,
        "audio_path": new_file,
        "replaced": True,
        "restored": _REPLACE_RESTORED,
        "not_restored": [],
        "lost": ["envelopes", "warp_markers"],
    }
    new = slot.clip
    assert new is not old
    assert new.file_path == new_file
    assert (new.name, new.gain, new.pitch_fine, new.warp_mode) == ("Old", 0.7, 12.5, 4)
    assert (new.loop_start, new.loop_end, new.start_marker, new.end_marker) == (
        10.0,
        12.0,
        9.0,
        12.0,
    )
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_live_backend_clip_file_replace_rejects_bad_targets(tmp_path: Path) -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    new_file = _audio_file(tmp_path)
    song.tracks[0].clip_slots[0].clip = _Clip(length=4.0)
    old = _SessionAudioClip("/old/old.wav")
    song.tracks[1].clip_slots[0].clip = old

    for track, clip, path in (
        (0, 0, new_file),  # MIDI clip
        (1, 1, new_file),  # empty slot
        (1, 0, str(tmp_path / "missing.wav")),
    ):
        with pytest.raises(CommandError) as exc:
            backend.clip_file_replace(track, clip, path)
        assert exc.value.code == "INVALID_ARGUMENT"
    assert song.tracks[1].clip_slots[0].clip is old
    assert song.undo_steps_begun == 0


def test_live_backend_clip_file_replace_create_failure_closes_undo_step(tmp_path: Path) -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    new_file = _audio_file(tmp_path)
    slot = song.tracks[1].clip_slots[0]

    def refuse(path: str) -> None:
        raise RuntimeError("unsupported file")

    def create_nothing(path: str) -> None:
        return None

    for create in (refuse, create_nothing):
        slot.clip = _SessionAudioClip("/old/old.wav")
        slot.create_audio_clip = create  # type: ignore[method-assign]
        with pytest.raises(CommandError) as exc:
            backend.clip_file_replace(1, 0, new_file)
        assert exc.value.code == "INTERNAL_ERROR"
        assert "undo" in exc.value.hint.lower()
    assert song.undo_steps_begun == song.undo_steps_ended == 2


def test_live_backend_arrangement_clip_file_replace_reports_unkept_stretched_span(
    tmp_path: Path,
) -> None:
    class _StretchedLoopClip(_ArrangementAudioClip):
        # A looped clip dragged out over several loop lengths: the span is not the loop.
        end_time = 20.0

    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    track = surface.song().tracks[1]
    old = _StretchedLoopClip("old", 4.0, "/old/old.wav")
    old.loop_end = 4.0
    track.arrangement_clips.append(old)

    result = backend.arrangement_clip_file_replace(1, 0, _audio_file(tmp_path))

    assert result["not_restored"] == ["end_time"]
    assert "loop_end" in result["restored"]
    new = track.arrangement_clips[0]
    assert (new.loop_start, new.loop_end, new.end_time) == (0.0, 4.0, 8.0)


def test_live_backend_arrangement_clip_file_replace_keeps_span(tmp_path: Path) -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    new_file = _audio_file(tmp_path)
    track = song.tracks[1]
    track.create_audio_clip("/old/old.wav", 4.0)
    track.create_audio_clip("/old/next.wav", 16.0)
    old = track.arrangement_clips[0]
    old.warping = False
    old.loop_end = 6.0
    old.end_marker = 6.0
    old.gain = 0.9

    result = backend.arrangement_clip_file_replace(1, 0, new_file)

    # Ranges inside the new clip's loop are written start first.
    restored = [
        *_REPLACE_RESTORED[:9],
        "loop_start",
        "loop_end",
        "start_marker",
        "end_marker",
        *_REPLACE_RESTORED[13:],
    ]
    assert result == {
        "track": 1,
        "index": 0,
        "audio_path": new_file,
        "replaced": True,
        "restored": [*restored, "end_time"],
        "not_restored": [],
        "lost": [],
    }
    new = track.arrangement_clips[0]
    assert (new.file_path, new.start_time, new.end_time, new.gain) == (new_file, 4.0, 10.0, 0.9)
    assert track.arrangement_clips[1].start_time == 16.0
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_live_backend_arrangement_clip_file_replace_reports_ignored_writes(
    tmp_path: Path,
) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    new_file = _audio_file(tmp_path)
    track = surface.song().tracks[1]
    track.create_audio_clip("/old/old.wav", 0.0)
    track.arrangement_clips[0].loop_end = 6.0
    track.arrangement_audio_clip_type = _LoopEndIgnoringArrangementAudioClip

    result = backend.arrangement_clip_file_replace(1, 0, new_file)

    assert result["not_restored"] == ["loop_end", "end_time"]
    assert result["lost"] == ["warp_markers"]
    assert track.arrangement_clips[0].end_time == 8.0


def test_live_backend_arrangement_clip_file_replace_rejects_midi_clip(tmp_path: Path) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    surface.song().tracks[0].create_midi_clip(0.0, 4.0)

    with pytest.raises(CommandError) as exc:
        backend.arrangement_clip_file_replace(0, 0, _audio_file(tmp_path))
    assert exc.value.code == "INVALID_ARGUMENT"
    assert surface.song().undo_steps_begun == 0


def test_live_backend_arrangement_clip_create_midi_focuses_arranger_view() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    result = backend.arrangement_clip_create(track=0, start_time=8.0, length=4.0, audio_path=None)

    assert result == {
        "track": 0,
        "start_time": 8.0,
        "length": 4.0,
        "kind": "midi",
        "arrangement_view_focused": True,
        "created": True,
    }
    assert surface.song().tracks[0].arrangement_midi_clips == [(8.0, 4.0)]
    assert surface.application().view.focused_views == ["Arranger"]


@pytest.mark.parametrize("audio_path", ["/tmp/loop.wav", "C:/tmp/loop.wav"])
def test_live_backend_arrangement_clip_create_audio_uses_absolute_audio_path(
    audio_path: str,
) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    result = backend.arrangement_clip_create(
        track=1,
        start_time=16.0,
        length=8.0,
        audio_path=audio_path,
    )

    assert result == {
        "track": 1,
        "start_time": 16.0,
        "length": 8.0,
        "kind": "audio",
        "audio_path": audio_path,
        "arrangement_view_focused": True,
        "created": True,
    }
    assert surface.song().tracks[1].arrangement_audio_clips == [(audio_path, 16.0)]
    assert surface.application().view.focused_views == ["Arranger"]


@pytest.mark.parametrize("length", [4.0, 12.0])
def test_live_backend_arrangement_clip_create_audio_sets_span_through_loop_end(
    length: float,
) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    result = backend.arrangement_clip_create(
        track=1, start_time=0.0, length=length, audio_path="/tmp/loop.wav"
    )

    props = backend.arrangement_clip_props_get(track=1, index=0)
    assert result["length"] == length
    assert (props["length"], props["loop_start"], props["loop_end"]) == (length, 0.0, length)
    assert props["looping"] is True


def test_live_backend_arrangement_clip_create_audio_fails_when_live_keeps_the_span() -> None:
    surface = _SurfaceStub()
    surface.song().tracks[1].arrangement_audio_clip_type = _LoopEndIgnoringArrangementAudioClip
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_create(
            track=1, start_time=0.0, length=4.0, audio_path="/tmp/loop.wav"
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {
        "track": 1,
        "index": 0,
        "requested_length": 4.0,
        "actual_length": 8.0,
        "warping": True,
        "looping": True,
    }


def test_live_backend_arrangement_clip_create_rejects_track_kind_audio_path_mismatch() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as midi_with_audio_path_exc:
        backend.arrangement_clip_create(
            track=0,
            start_time=0.0,
            length=4.0,
            audio_path="/tmp/x.wav",
        )
    with pytest.raises(CommandError) as audio_without_audio_path_exc:
        backend.arrangement_clip_create(track=1, start_time=0.0, length=4.0, audio_path=None)

    assert midi_with_audio_path_exc.value.code == "INVALID_ARGUMENT"
    assert audio_without_audio_path_exc.value.code == "INVALID_ARGUMENT"


def test_live_backend_arrangement_clip_create_requires_arranger_focus_api() -> None:
    surface = _SurfaceStub()
    surface.application().view = object()
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_arrangement_clip_create_requires_track_create_api() -> None:
    class _TrackWithoutMidiArrangementClip:
        def __init__(self, original: _Track) -> None:
            self.name = original.name
            self.has_audio_input = original.has_audio_input
            self.has_midi_input = original.has_midi_input
            self.mute = original.mute
            self.solo = original.solo
            self.arm = original.arm
            self.mixer_device = original.mixer_device
            self.clip_slots = original.clip_slots
            self.devices = original.devices

    class _TrackWithoutAudioArrangementClip:
        def __init__(self, original: _Track) -> None:
            self.name = original.name
            self.has_audio_input = original.has_audio_input
            self.has_midi_input = original.has_midi_input
            self.mute = original.mute
            self.solo = original.solo
            self.arm = original.arm
            self.mixer_device = original.mixer_device
            self.clip_slots = original.clip_slots
            self.devices = original.devices
            self.create_midi_clip = original.create_midi_clip

    midi_surface = _SurfaceStub()
    midi_surface.song().tracks[0] = _TrackWithoutMidiArrangementClip(midi_surface.song().tracks[0])
    midi_backend = LiveBackend(midi_surface)
    with pytest.raises(CommandError) as midi_exc:
        midi_backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)

    audio_surface = _SurfaceStub()
    audio_surface.song().tracks[1] = _TrackWithoutAudioArrangementClip(
        audio_surface.song().tracks[1]
    )
    audio_backend = LiveBackend(audio_surface)
    with pytest.raises(CommandError) as audio_exc:
        audio_backend.arrangement_clip_create(
            track=1,
            start_time=0.0,
            length=4.0,
            audio_path="/tmp/clip.wav",
        )

    assert midi_exc.value.code == "INVALID_ARGUMENT"
    assert midi_exc.value.details == {"reason": "not_supported_by_live_api"}
    assert audio_exc.value.code == "INVALID_ARGUMENT"
    assert audio_exc.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_arrangement_clip_list_supports_all_tracks_and_filter() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.arrangement_clip_create(track=0, start_time=8.0, length=4.0, audio_path=None)
    backend.arrangement_clip_create(track=1, start_time=16.0, length=8.0, audio_path="/tmp/x.wav")

    listed_all = backend.arrangement_clip_list(track=None)
    listed_track_1 = backend.arrangement_clip_list(track=1)

    assert listed_all["track"] is None
    assert listed_all["clip_count"] == 2
    assert listed_all["clips"][0]["track"] == 0
    assert listed_all["clips"][0]["start_time"] == 8.0
    assert listed_all["clips"][1]["track"] == 1
    assert listed_all["clips"][1]["is_audio_clip"] is True

    assert listed_track_1["track"] == 1
    assert listed_track_1["clip_count"] == 1
    assert listed_track_1["clips"][0]["track"] == 1
    assert listed_track_1["clips"][0]["is_midi_clip"] is False


class _GroupTrack:
    """A group track: Live raises on arrangement_clips (Main, Group and Return Tracks)."""

    name = "Group"
    is_foldable = True

    @property
    def arrangement_clips(self) -> list[Any]:
        raise RuntimeError("Main, Group and Return Tracks have no arrangement clips")


def test_live_backend_arrangement_clip_list_skips_group_tracks() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.arrangement_clip_create(track=0, start_time=4.0, length=4.0, audio_path=None)
    surface.song().tracks.insert(0, _GroupTrack())

    listed_all = backend.arrangement_clip_list(track=None)

    assert listed_all["clip_count"] == 1
    assert listed_all["clips"][0]["track"] == 1
    assert listed_all["clips"][0]["start_time"] == 4.0


def test_live_backend_arrangement_clip_list_rejects_group_track_filter() -> None:
    surface = _SurfaceStub()
    surface.song().tracks.insert(0, _GroupTrack())
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_list(track=0)

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert "group track" in exc_info.value.message


def test_live_backend_arrangement_clip_list_requires_arrangement_clips_api() -> None:
    class _TrackWithoutArrangementClips:
        def __init__(self, original: _Track) -> None:
            self.name = original.name
            self.has_audio_input = original.has_audio_input
            self.has_midi_input = original.has_midi_input
            self.mute = original.mute
            self.solo = original.solo
            self.arm = original.arm
            self.mixer_device = original.mixer_device
            self.clip_slots = original.clip_slots
            self.devices = original.devices
            self.create_midi_clip = original.create_midi_clip
            self.create_audio_clip = original.create_audio_clip

    surface = _SurfaceStub()
    surface.song().tracks[0] = _TrackWithoutArrangementClips(surface.song().tracks[0])
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_list(track=None)

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_arrangement_clip_create_midi_accepts_notes_payload() -> None:
    backend = LiveBackend(_SurfaceStub())

    created = backend.arrangement_clip_create(
        track=0,
        start_time=0.0,
        length=4.0,
        audio_path=None,
        notes=[_note()],
    )
    notes = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert created["notes_added"] == 1
    assert notes["note_count"] == 1


def test_live_backend_arrangement_clip_create_writes_notes_to_the_new_clip() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(track=0, start_time=8.0, length=4.0, audio_path=None)

    backend.arrangement_clip_create(
        track=0,
        start_time=0.0,
        length=4.0,
        audio_path=None,
        notes=[_note()],
    )

    def note_count(index: int) -> int:
        return backend.arrangement_clip_notes_get(
            track=0, index=index, start_time=None, end_time=None, pitch=None
        )["note_count"]

    clips = backend.services.scenes_arrangement._arrangement_clips(0)  # noqa: SLF001
    assert [clip.start_time for clip in clips] == [0.0, 8.0]
    assert note_count(0) == 1
    assert note_count(1) == 0


def test_live_backend_arrangement_clip_create_audio_sets_length_on_the_new_clip() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(track=1, start_time=16.0, length=12.0, audio_path="/tmp/a.wav")

    backend.arrangement_clip_create(track=1, start_time=0.0, length=4.0, audio_path="/tmp/b.wav")

    clips = backend.services.scenes_arrangement._arrangement_clips(1)  # noqa: SLF001
    assert [(clip.start_time, clip.length) for clip in clips] == [(0.0, 4.0), (16.0, 12.0)]


def test_live_backend_arrangement_clip_notes_add_not_supported_by_live_api() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)
    clip = backend.services.scenes_arrangement._arrangement_clips(0)[0]  # noqa: SLF001
    clip.add_new_notes = None

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_notes_add(track=0, index=0, notes=[_note()])

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_clip_warp_marker_add_uses_live_dict_api_with_optional_sample_time() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    _set_audio_source_clip(song, track=1, clip=0, length=64.0, file_path="/tmp/source.wav")
    clip = song.tracks[1].clip_slots[0].clip
    assert clip is not None
    clip.warping = True
    calls: list[dict[str, float]] = []

    def _add_warp_marker(marker: dict[str, float]) -> None:
        calls.append(dict(marker))

    clip.add_warp_marker = _add_warp_marker  # type: ignore[attr-defined]

    backend = LiveBackend(surface)
    result = backend.clip_warp_marker_add(track=1, clip=0, beat_time=32.0, sample_time=None)

    assert calls == [{"beat_time": 32.0}]
    assert result == {
        "track": 1,
        "clip": 0,
        "beat_time": 32.0,
        "sample_time": None,
        "created": True,
    }


def test_live_backend_clip_warp_marker_add_passes_sample_time_when_provided() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    _set_audio_source_clip(song, track=1, clip=0, length=64.0, file_path="/tmp/source.wav")
    clip = song.tracks[1].clip_slots[0].clip
    assert clip is not None
    clip.warping = True
    calls: list[dict[str, float]] = []

    def _add_warp_marker(marker: dict[str, float]) -> None:
        calls.append(dict(marker))

    clip.add_warp_marker = _add_warp_marker  # type: ignore[attr-defined]

    backend = LiveBackend(surface)
    result = backend.clip_warp_marker_add(track=1, clip=0, beat_time=32.0, sample_time=18.392)

    assert calls == [{"beat_time": 32.0, "sample_time": 18.392}]
    assert result["sample_time"] == 18.392


def test_live_12_warp_marker_object_order_is_checked_and_sample_time_interpolated(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import sys
    import types

    from remote_script.AbletonCliRemote.live_backend_parts.tracks_clips import (
        LiveBackendTracksClipsMixin as Clips,
    )
    from remote_script.AbletonCliRemote.live_backend_parts.tracks_clips import (
        interpolate_sample_time,
    )

    class WarpMarker:
        # positional order is (sample_time, beat_time)
        def __init__(self, sample_time: float, beat_time: float) -> None:
            self.sample_time = sample_time
            self.beat_time = beat_time

    class Clip:
        def __init__(self) -> None:
            self.warp_markers = [WarpMarker(0.0, 0.0), WarpMarker(4.0, 8.0)]

        def add_warp_marker(self, marker: WarpMarker) -> None:
            assert isinstance(marker, WarpMarker)
            self.warp_markers.append(marker)

        def remove_warp_marker(self, beat_time: float) -> None:
            self.warp_markers = [m for m in self.warp_markers if m.beat_time != beat_time]

    live = types.SimpleNamespace(Clip=types.SimpleNamespace(WarpMarker=WarpMarker))
    monkeypatch.setitem(sys.modules, "Live", live)
    clip = Clip()
    sample = Clips._add_live_warp_marker(clip, WarpMarker, 2.0, None)
    assert sample == 1.0
    assert sorted(m.beat_time for m in clip.warp_markers) == [0.0, 2.0, 8.0]

    assert interpolate_sample_time([(0.0, 0.0), (4.0, 2.0)], 6.0) == 3.0
    assert interpolate_sample_time([(0.0, 0.0)], 1.0) is None


def test_clip_duplicate_copies_audio_clips_slot_to_slot() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    _set_audio_source_clip(song, track=1, clip=0, length=8.0, file_path="/tmp/loop.wav")
    source_slot = song.tracks[1].clip_slots[0]
    copies: list[object] = []
    source_slot.duplicate_clip_to = copies.append  # type: ignore[attr-defined]
    while len(song.tracks[1].clip_slots) < 3:
        song.tracks[1].clip_slots.append(type(source_slot)())

    result = LiveBackend(surface).clip_duplicate(1, 0, dst_clip=2)

    assert copies == [song.tracks[1].clip_slots[2]]
    assert (result["duplicated"], result["note_count"]) == (True, 0)


def test_clip_gain_uses_the_display_curve_on_live() -> None:
    from remote_script.AbletonCliRemote.live_backend_parts.tracks_clips import (
        clip_gain_db,
        set_clip_gain_db,
    )

    class Clip:
        # a made-up fader curve: 0..1 maps to -70..+24 dB
        gain = 0.5

        @property
        def gain_display_string(self) -> str:
            return f"{-70.0 + 94.0 * self.gain**0.5:.1f} dB"

    clip = Clip()
    shown = set_clip_gain_db(clip, -3.0)
    assert shown is not None and abs(shown + 3.0) <= 0.1
    assert clip_gain_db(clip) == shown


def test_live_backend_clip_warp_marker_move_and_remove_call_live_api() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    _set_audio_source_clip(song, track=1, clip=0, length=64.0, file_path="/tmp/source.wav")
    clip = song.tracks[1].clip_slots[0].clip
    assert clip is not None
    clip.warping = True
    moves: list[tuple[float, float]] = []
    removes: list[float] = []

    def _move_warp_marker(beat_time: float, distance: float) -> None:
        moves.append((beat_time, distance))

    def _remove_warp_marker(beat_time: float) -> None:
        removes.append(beat_time)

    clip.move_warp_marker = _move_warp_marker  # type: ignore[attr-defined]
    clip.remove_warp_marker = _remove_warp_marker  # type: ignore[attr-defined]

    backend = LiveBackend(surface)
    moved = backend.clip_warp_marker_move(track=1, clip=0, beat_time=32.0, distance=-0.5)
    removed = backend.clip_warp_marker_remove(track=1, clip=0, beat_time=32.0)

    assert moves == [(32.0, -0.5)]
    assert removes == [32.0]
    assert moved == {"track": 1, "clip": 0, "beat_time": 32.0, "distance": -0.5, "moved": True}
    assert removed == {"track": 1, "clip": 0, "beat_time": 32.0, "removed": True}


def test_live_backend_arrangement_clip_create_accepts_tuple_container() -> None:
    surface = _SurfaceStub()
    surface.song().tracks[0] = _TupleArrangementTrack(surface.song().tracks[0])
    backend = LiveBackend(surface)

    created = backend.arrangement_clip_create(
        track=0,
        start_time=0.0,
        length=4.0,
        audio_path=None,
        notes=[_note()],
    )
    notes = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert created["kind"] == "midi"
    assert created["notes_added"] == 1
    assert notes["note_count"] == 1


def test_live_backend_arrangement_clip_notes_lifecycle() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)

    added = backend.arrangement_clip_notes_add(track=0, index=0, notes=[_note()])
    gotten = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=0.0,
        end_time=4.0,
        pitch=60,
    )
    cleared = backend.arrangement_clip_notes_clear(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=60,
    )
    replaced = backend.arrangement_clip_notes_replace(
        track=0,
        index=0,
        notes=[{**_note(), "pitch": 62}],
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert added["note_count"] == 1
    assert gotten["note_count"] == 1
    assert cleared["cleared_count"] == 1
    assert replaced["added_count"] == 1


def test_live_backend_arrangement_clip_notes_rejects_non_midi_clip() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(track=1, start_time=0.0, length=4.0, audio_path="/tmp/x.wav")

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_notes_get(
            track=1,
            index=0,
            start_time=None,
            end_time=None,
            pitch=None,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_arrangement_clip_notes_import_browser_cleans_up_temporary_track() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)

    result = backend.arrangement_clip_notes_import_browser(
        track=0,
        index=0,
        target_uri=None,
        target_path="sounds/Bass Loop.alc",
        mode="replace",
        import_length=True,
        import_groove=True,
    )
    notes = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert result["notes_imported"] == 1
    assert result["length_imported"] is True
    assert result["groove_imported"] is True
    assert len(surface.song().tracks) == 2
    assert notes["note_count"] == 1


def test_live_backend_arrangement_clip_notes_import_browser_works_without_selected_scene() -> None:
    surface = _SurfaceStub()
    surface.song().view.selected_scene = None
    backend = LiveBackend(surface)
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)

    result = backend.arrangement_clip_notes_import_browser(
        track=0,
        index=0,
        target_uri=None,
        target_path="sounds/Bass Loop.alc",
        mode="replace",
        import_length=False,
        import_groove=False,
    )
    notes = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert result["notes_imported"] == 1
    assert len(surface.song().tracks) == 2
    assert notes["note_count"] == 1


def test_live_backend_arrangement_clip_notes_import_browser_parses_alc_file_when_load_has_no_clip(
    tmp_path: Path,
) -> None:
    alc_path = tmp_path / "External Pattern.alc"
    alc_xml = """<?xml version="1.0" encoding="UTF-8"?>
<Ableton>
  <LiveSet>
    <MidiClip>
      <CurrentEnd Value="2" />
      <GrooveSettings>
        <GrooveId Value="-1" />
      </GrooveSettings>
      <Notes>
        <KeyTracks>
          <KeyTrack Id="1">
            <Notes>
              <MidiNoteEvent Time="0" Duration="0.5" Velocity="100" OffVelocity="64" NoteId="1" />
              <MidiNoteEvent Time="1" Duration="0.5" Velocity="90" OffVelocity="64" NoteId="2" />
            </Notes>
            <MidiKey Value="60" />
          </KeyTrack>
        </KeyTracks>
      </Notes>
    </MidiClip>
  </LiveSet>
</Ableton>
"""
    alc_path.write_bytes(gzip_compress(alc_xml.encode("utf-8")))

    surface = _SurfaceStub()
    browser = _Browser(surface.song())
    external_item = _ExternalMidiClipItem(uri="clip:external-alc", file_path=str(alc_path))
    browser.sounds.children.append(external_item)
    browser.load_item = lambda _item: None
    surface._app.browser = browser

    backend = LiveBackend(surface)
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)

    result = backend.arrangement_clip_notes_import_browser(
        track=0,
        index=0,
        target_uri="clip:external-alc",
        target_path=None,
        mode="replace",
        import_length=True,
        import_groove=False,
    )
    notes = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert result["notes_imported"] == 2
    assert result["length_imported"] is True
    assert notes["note_count"] == 2
    assert len(surface.song().tracks) == 2


def test_live_backend_arrangement_clip_delete_modes() -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)
    backend.arrangement_clip_create(track=0, start_time=8.0, length=4.0, audio_path=None)
    backend.arrangement_clip_create(track=0, start_time=20.0, length=4.0, audio_path=None)

    deleted_index = backend.arrangement_clip_delete(
        track=0,
        index=0,
        start=None,
        end=None,
        delete_all=False,
    )
    deleted_range = backend.arrangement_clip_delete(
        track=0,
        index=None,
        start=7.0,
        end=19.0,
        delete_all=False,
    )
    deleted_all = backend.arrangement_clip_delete(
        track=0,
        index=None,
        start=None,
        end=None,
        delete_all=True,
    )

    assert deleted_index["mode"] == "index"
    assert deleted_index["deleted_count"] == 1
    assert deleted_range["mode"] == "range"
    assert deleted_range["deleted_count"] == 1
    assert deleted_all["mode"] == "all"
    assert deleted_all["deleted_count"] == 1


def test_live_backend_arrangement_clip_delete_uses_track_delete_clip_for_tuple_container() -> None:
    surface = _SurfaceStub()
    surface.song().tracks[0] = _TupleArrangementTrack(surface.song().tracks[0])
    backend = LiveBackend(surface)
    backend.arrangement_clip_create(track=0, start_time=0.0, length=4.0, audio_path=None)
    backend.arrangement_clip_create(track=0, start_time=8.0, length=4.0, audio_path=None)

    deleted = backend.arrangement_clip_delete(
        track=0,
        index=0,
        start=None,
        end=None,
        delete_all=False,
    )
    listed = backend.arrangement_clip_list(track=0)

    assert deleted["mode"] == "index"
    assert deleted["deleted_count"] == 1
    assert listed["clip_count"] == 1
    assert listed["clips"][0]["start_time"] == 8.0


def test_live_backend_arrangement_from_session_repeats_midi_and_audio() -> None:
    surface = _SurfaceStub()
    source_midi_slot = surface.song().tracks[0].clip_slots[0]
    source_midi_slot.create_clip(2.0)
    assert source_midi_slot.clip is not None
    source_midi_slot.clip.set_notes(((60, 0.0, 0.5, 100, False),))
    _set_audio_source_clip(
        surface.song(),
        track=1,
        clip=0,
        length=4.0,
        file_path="/tmp/Bass Loop.wav",
    )

    backend = LiveBackend(surface)
    payload = backend.arrangement_from_session([{"scene": 0, "duration_beats": 6.0}])
    midi_notes = backend.arrangement_clip_notes_get(
        track=0,
        index=0,
        start_time=None,
        end_time=None,
        pitch=None,
    )

    assert payload["scene_count"] == 1
    assert payload["total_created"] == 3
    assert midi_notes["note_count"] == 3
    assert surface.song().tracks[1].arrangement_audio_clips == [
        ("/tmp/Bass Loop.wav", 0.0),
        ("/tmp/Bass Loop.wav", 4.0),
    ]


@pytest.mark.parametrize(
    "operation",
    (
        "song_new",
        "song_save",
        "song_export_audio",
        "arrangement_record_start",
        "arrangement_record_stop",
    ),
)
def test_live_backend_high_difficulty_commands_raise_explicit_not_supported(operation: str) -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        if operation == "song_new":
            backend.song_new()
        elif operation == "song_save":
            backend.song_save("/tmp/demo.als")
        elif operation == "song_export_audio":
            backend.song_export_audio("/tmp/demo.wav")
        elif operation == "arrangement_record_start":
            backend.arrangement_record_start()
        else:
            backend.arrangement_record_stop()

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_stop_all_clips() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)

    result = backend.stop_all_clips()

    assert result == {"stopped": True}
    assert surface.song().stop_all_clips_calls == 1


def test_live_backend_track_mixer_controls() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.track_mute_set(0, True) == {"track": 0, "mute": True}
    assert backend.track_mute_get(0) == {"track": 0, "mute": True}
    assert backend.track_solo_set(0, True) == {"track": 0, "solo": True}
    assert backend.track_solo_get(0) == {"track": 0, "solo": True}
    assert backend.track_arm_set(0, True) == {"track": 0, "arm": True}
    assert backend.track_arm_get(0) == {"track": 0, "arm": True}
    assert backend.track_panning_set(0, -0.4) == {"track": 0, "panning": -0.4}
    assert backend.track_panning_get(0) == {"track": 0, "panning": -0.4}
    assert backend.track_send_get(0, 1) == {"track": 0, "send": 1, "value": 0.2}
    assert backend.track_send_set(0, 1, 0.6) == {"track": 0, "send": 1, "value": 0.6}


def test_live_backend_return_track_controls() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.return_tracks_list() == {
        "return_tracks": [
            {
                "index": 0,
                "name": "Reverb",
                "mute": False,
                "solo": False,
                "volume": 0.75,
                "devices": [{"index": 0, "name": "Utility"}],
            },
            {
                "index": 1,
                "name": "Delay",
                "mute": False,
                "solo": False,
                "volume": 0.75,
                "devices": [{"index": 0, "name": "Utility"}],
            },
        ]
    }
    assert backend.return_track_volume_set(0, 0.5) == {"return_track": 0, "volume": 0.5}
    assert backend.return_track_mute_set(0, True) == {"return_track": 0, "mute": True}
    assert backend.return_track_solo_get(0) == {"return_track": 0, "solo": False}


def test_live_backend_master_commands() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.master_info() == {"name": "Master", "volume": 0.75, "panning": 0.0}
    assert backend.master_volume_get() == {"volume": 0.75}
    assert backend.master_panning_get() == {"panning": 0.0}
    result = backend.master_devices_list()
    assert result["devices"][0]["index"] == 0
    assert result["devices"][0]["name"] == "Limiter"
    assert result["devices"][0]["class_name"] == "AudioEffect"
    assert result["devices"][0]["type"] == "audio_effect"
    assert "track_stable_ref" not in result["devices"][0]
    assert result["devices"][0]["stable_ref"].startswith("device:")
    assert result["devices"][0]["parameters"] == [
        {
            "index": 0,
            "stable_ref": result["devices"][0]["parameters"][0]["stable_ref"],
            "name": "Threshold",
            "value": 0.0,
        }
    ]
    assert result["devices"][0]["parameters"][0]["stable_ref"].startswith("parameter:")


def test_live_backend_mixer_and_track_routing_commands() -> None:
    backend = LiveBackend(_SurfaceStub())

    assert backend.mixer_crossfader_set(0.25) == {"value": 0.25}
    assert backend.mixer_cue_volume_get() == {"value": 0.85}
    assert backend.mixer_cue_routing_set("Ext. Out") == {
        "routing": "Ext. Out",
        "available_routings": ["Master", "Ext. Out"],
    }
    assert backend.track_routing_input_get(0) == {
        "track": 0,
        "current": {"type": "Ext. In", "channel": "1/2"},
        "available": {"types": ["Ext. In"], "channels": ["1/2", "3/4"]},
    }
    assert backend.track_routing_output_set(0, "Master", "3/4") == {
        "track": 0,
        "current": {"type": "Master", "channel": "3/4"},
        "available": {"types": ["Master"], "channels": ["1/2", "3/4"]},
    }


def test_live_backend_track_routing_set_rejects_unknown_values() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.track_routing_input_set(0, "Resampling", "1/2")

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_live_backend_track_routing_get_requires_live_api_support() -> None:
    class _TrackNoRouting:
        def __init__(self, original: _Track) -> None:
            self.name = original.name
            self.has_audio_input = original.has_audio_input
            self.has_midi_input = original.has_midi_input
            self.mute = original.mute
            self.solo = original.solo
            self.arm = original.arm
            self.mixer_device = original.mixer_device
            self.clip_slots = original.clip_slots
            self.devices = original.devices

    surface = _SurfaceStub()
    surface.song().tracks[0] = _TrackNoRouting(surface.song().tracks[0])
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.track_routing_input_get(0)

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.details == {"reason": "not_supported_by_live_api"}


def test_live_backend_track_arm_set_rejects_unarmable_track() -> None:
    class _TrackNoArm:
        def __init__(self, original: _Track) -> None:
            self.name = original.name
            self.has_audio_input = original.has_audio_input
            self.has_midi_input = original.has_midi_input
            self.mute = original.mute
            self.solo = original.solo
            self.mixer_device = original.mixer_device
            self.clip_slots = original.clip_slots
            self.devices = original.devices

    surface = _SurfaceStub()
    surface.song().tracks[0] = _TrackNoArm(surface.song().tracks[0])
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.track_arm_set(0, True)
    assert exc_info.value.code == "INVALID_ARGUMENT"


class _RoutingTarget:
    # Live 12 Track.RoutingType/RoutingChannel: display_name only; str() is the repr.
    def __init__(self, display_name: str) -> None:
        self.display_name = display_name


def test_live_backend_track_routing_uses_display_name_for_routing_objects() -> None:
    surface = _SurfaceStub()
    track = surface.song().tracks[0]
    ext_in = _RoutingTarget("Ext. In")
    resampling = _RoutingTarget("Resampling")
    ch12 = _RoutingTarget("1/2")
    track.available_input_routing_types = [ext_in, resampling]
    track.available_input_routing_channels = [ch12]
    track.input_routing_type = ext_in
    track.input_routing_channel = ch12
    backend = LiveBackend(surface)

    payload = backend.track_routing_input_get(0)
    assert payload["current"] == {"type": "Ext. In", "channel": "1/2"}
    assert payload["available"] == {"types": ["Ext. In", "Resampling"], "channels": ["1/2"]}

    updated = backend.track_routing_input_set(0, "Resampling", "1/2")
    assert updated["current"]["type"] == "Resampling"
    assert track.input_routing_type is resampling
    assert track.input_routing_channel is ch12


def test_live_backend_track_routing_set_with_none_channel_keeps_live_default() -> None:
    surface = _SurfaceStub()
    track = surface.song().tracks[0]
    ext_in = _RoutingTarget("Ext. In")
    resampling = _RoutingTarget("Resampling")

    class _AutoChannelTrackProxy:
        # Live resets routing channels when the routing type changes.
        def __init__(self, target) -> None:  # noqa: ANN001
            object.__setattr__(self, "_target", target)
            object.__setattr__(self, "available_input_routing_types", [ext_in, resampling])
            object.__setattr__(self, "input_routing_type", ext_in)

        def __getattr__(self, name):  # noqa: ANN001, ANN204
            if name == "available_input_routing_channels":
                current = object.__getattribute__(self, "input_routing_type")
                if current is resampling:
                    return [_RoutingTarget("")]
                return [_RoutingTarget("1"), _RoutingTarget("2")]
            if name == "input_routing_channel":
                return self.available_input_routing_channels[0]
            return getattr(object.__getattribute__(self, "_target"), name)

        def __setattr__(self, name, value) -> None:  # noqa: ANN001
            if name in ("input_routing_type", "input_routing_channel"):
                object.__setattr__(self, name, value)
                return
            setattr(object.__getattribute__(self, "_target"), name, value)

    surface.song().tracks[0] = _AutoChannelTrackProxy(track)
    backend = LiveBackend(surface)

    updated = backend.track_routing_input_set(0, "Resampling", None)

    assert updated["current"]["type"] == "Resampling"
    assert updated["current"]["channel"] == ""
    assert updated["available"]["channels"] == [""]


def test_live_backend_clip_notes_cover_a_loop_past_the_clip_length() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.create_clip(0, 1, 8.0)
    backend.add_notes_to_clip(
        0,
        1,
        [{"pitch": 60, "start_time": 12.0, "duration": 1.0, "velocity": 100, "mute": False}],
    )
    clip = surface.song().tracks[0].clip_slots[1].clip
    # Loop 8..16: Live reports length 8, but the note at 12 sits inside the loop.
    clip.loop_start, clip.loop_end, clip.start_marker, clip.end_marker = 8.0, 16.0, 8.0, 16.0

    assert backend.get_clip_notes(0, 1, None, None, None)["note_count"] == 1
    backend.clear_clip_notes(0, 1, None, None, None)
    assert backend.get_clip_notes(0, 1, None, None, None)["note_count"] == 0


def test_live_backend_load_new_mode_rejects_notes_mode_without_creating_track() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    track_count = len(surface.song().tracks)

    with pytest.raises(CommandError) as exc_info:
        backend.load_instrument_or_effect(
            0,
            uri=None,
            path="sounds/Bass Loop.alc",
            target_track_mode="new",
            clip_slot=0,
            notes_mode="replace",
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.message == "notes_mode requires target_track_mode=existing"
    assert len(surface.song().tracks) == track_count


def test_live_backend_clip_cut_to_drum_rack_rejects_occupied_trigger_slot_early() -> None:
    surface = _live_12_3_surface()
    backend = LiveBackend(surface)
    backend.create_clip(0, 1, 4.0)
    device_count = len(surface.song().tracks[0].devices)

    with pytest.raises(CommandError) as exc_info:
        backend.clip_cut_to_drum_rack(
            source_track=None,
            source_clip=None,
            source_uri=None,
            source_path=None,
            source_file="/tmp/source.wav",
            source_file_duration_beats=8.0,
            target_track=0,
            grid=4.0,
            slice_count=None,
            slice_ranges=None,
            start_pad=0,
            create_trigger_clip=True,
            trigger_clip_slot=1,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.message == "Trigger clip slot already has a clip: 1"
    assert len(surface.song().tracks[0].devices) == device_count


def test_live_backend_clip_cut_to_drum_rack_rejects_bad_trigger_slot_before_new_track() -> None:
    surface = _live_12_3_surface()
    backend = LiveBackend(surface)
    track_count = len(surface.song().tracks)

    with pytest.raises(CommandError) as exc_info:
        backend.clip_cut_to_drum_rack(
            source_track=None,
            source_clip=None,
            source_uri=None,
            source_path=None,
            source_file="/tmp/source.wav",
            source_file_duration_beats=8.0,
            target_track=None,
            grid=4.0,
            slice_count=None,
            slice_ranges=None,
            start_pad=0,
            create_trigger_clip=True,
            trigger_clip_slot=5,
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert exc_info.value.message == "clip out of range: 5"
    assert len(surface.song().tracks) == track_count


def test_live_backend_stable_ref_skips_locator_scan_for_live_ptr_targets(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    class _PtrDevice:
        _live_ptr = 4242

    backend = LiveBackend(_SurfaceStub())
    calls: list[str] = []
    monkeypatch.setattr(
        backend.context,
        "_stable_ref_locator",
        lambda kind, target: calls.append(kind),
    )

    first = backend.context._stable_ref("device", _PtrDevice())
    second = backend.context._stable_ref("device", _PtrDevice())

    assert first == second
    assert calls == []


def test_live_backend_load_rehome_finds_selected_scene_through_fresh_wrappers() -> None:
    class _SceneProxy:
        def __init__(self, scene: _Scene) -> None:
            self.name = scene.name
            self._live_ptr = id(scene)

    class _ProxySceneView:
        def __init__(self, song: _Song, selected: _Scene) -> None:
            self._song = song
            self._selected = selected
            self.selected_track = song.tracks[0]
            self.highlighted_clip_slot = None

        @property
        def selected_scene(self) -> _SceneProxy:
            return _SceneProxy(self._selected)

    class _ProxySceneSong(_Song):
        @property
        def scenes(self) -> list[_SceneProxy]:
            return [_SceneProxy(scene) for scene in self._stable_scenes]

        @scenes.setter
        def scenes(self, value: list[_Scene]) -> None:
            self._stable_scenes = list(value)

    surface = _SurfaceStub()
    song = _ProxySceneSong()
    song.view = _ProxySceneView(song, song._stable_scenes[1])  # type: ignore[assignment]
    surface._song_obj = song
    surface._app = _Application(song)
    browser = surface.application().browser
    original_load_item = browser.load_item

    def _load_item_force_new_track(item: _BrowserItem) -> None:
        if str(getattr(item, "uri", "")) != "clip:bass-loop-alc":
            original_load_item(item)
            return
        _append_imported_source_track(song, pitch=64)

    browser.load_item = _load_item_force_new_track  # type: ignore[method-assign]

    backend = LiveBackend(surface)
    loaded = backend.load_instrument_or_effect(
        0,
        uri=None,
        path="sounds/Bass Loop.alc",
        target_track_mode="existing",
        clip_slot=None,
    )

    assert loaded["clip_slot"] == 1
    assert len(song.tracks) == 2
    notes = backend.get_clip_notes(0, 1, None, None, None)
    assert [note["pitch"] for note in notes["notes"]] == [64]


def test_live_backend_clip_props_on_midi_clip_skips_gain(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.create_clip(0, 1, 4.0)
    clip = surface.song().tracks[0].clip_slots[1].clip

    def _audio_only(self: object) -> str:
        raise RuntimeError("Gain is only available for Audio Clips")

    # Live raises on gain access for MIDI clips instead of hiding the attribute.
    monkeypatch.setattr(type(clip), "gain_display_string", property(_audio_only), raising=False)
    props = backend.clip_props_get(0, 1)

    assert props["is_midi_clip"] is True
    assert props["gain_db"] is None


def test_live_backend_clip_gain_set_on_midi_clip_is_invalid_argument(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.create_clip(0, 1, 4.0)
    clip = surface.song().tracks[0].clip_slots[1].clip
    assert clip is not None

    def _audio_only(self: object) -> str:
        raise RuntimeError("Gain is only available for Audio Clips")

    monkeypatch.setattr(clip, "gain", 0.5, raising=False)
    monkeypatch.setattr(type(clip), "gain_display_string", property(_audio_only), raising=False)

    with pytest.raises(CommandError) as exc_info:
        backend.clip_gain_set(0, 1, -3.0)

    assert exc_info.value.code == RemoteErrorCode.INVALID_ARGUMENT
    assert clip.gain == 0.5


def test_live_backend_arrangement_clip_gain_set_on_midi_clip_is_invalid_argument() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    surface.song().tracks[0].create_midi_clip(0.0, 4.0)

    with pytest.raises(CommandError) as exc_info:
        backend.arrangement_clip_gain_set(0, 0, -3.0)

    assert exc_info.value.code == RemoteErrorCode.INVALID_ARGUMENT


def test_live_backend_create_clip_rejects_an_audio_track() -> None:
    backend = LiveBackend(_SurfaceStub())

    with pytest.raises(CommandError) as exc_info:
        backend.create_clip(1, 0, 4.0)  # "Track 2" is an audio track

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert not backend.context._clip_slot_at(1, 0).has_clip


def _cut_file(backend: LiveBackend, source_file: str, **overrides: Any) -> dict[str, Any]:
    args: dict[str, Any] = {
        "source_track": None,
        "source_clip": None,
        "source_uri": None,
        "source_path": None,
        "source_file": source_file,
        "source_file_duration_beats": 8.0,
        "target_track": None,
        "grid": 4.0,
        "slice_count": None,
        "slice_ranges": None,
        "start_pad": 0,
        "create_trigger_clip": False,
        "trigger_clip_slot": None,
        **overrides,
    }
    return backend.clip_cut_to_drum_rack(**args)


def test_clip_cut_to_drum_rack_rejects_a_missing_file_before_creating_a_track(
    tmp_path: Path,
) -> None:
    surface = _live_12_3_surface()
    song = surface.song()
    track_count = len(song.tracks)

    with pytest.raises(CommandError) as exc_info:
        _cut_file(LiveBackend(surface), str(tmp_path / "gone.wav"))

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert len(song.tracks) == track_count
    assert song.undo_steps_begun == 0


def test_clip_cut_to_drum_rack_is_one_undo_step(tmp_path: Path) -> None:
    surface = _live_12_3_surface()

    _cut_file(LiveBackend(surface), _sample_file(tmp_path))

    song = surface.song()
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_clip_duplicate_checks_every_destination_before_copying() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    slots = song.tracks[0].clip_slots
    slots.append(_ClipSlot())
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)
    backend.create_clip(0, 2, 4.0)

    for destinations in ([1, 2], [1, 9], [1, 1], [1, 0]):
        with pytest.raises(CommandError) as exc_info:
            backend.clip_duplicate(0, 0, dst_clips=destinations)
        assert exc_info.value.code == "INVALID_ARGUMENT"
        assert not slots[1].has_clip


def test_clip_duplicate_keeps_extended_note_fields_and_color() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)
    extended = {"probability": 0.5, "velocity_deviation": 12.0, "release_velocity": 30}
    backend.add_notes_to_clip(0, 0, [{**_note(), **extended}])
    backend.clip_color_set(0, 0, 255)

    backend.clip_duplicate(0, 0, dst_clip=1)

    copied = backend.get_clip_notes(0, 1, None, None, None)["notes"][0]
    assert {key: copied[key] for key in extended} == extended
    assert backend.clip_color_get(0, 1)["color"] == 255
    assert surface.song().undo_steps_begun == surface.song().undo_steps_ended == 1


def _failing_spec_factory(**_kwargs: Any) -> Any:
    raise ValueError("Live rejected the note")


@pytest.mark.parametrize("missing_api", [True, False])
def test_replace_clip_notes_keeps_the_old_notes_when_the_new_ones_cannot_be_written(
    monkeypatch: pytest.MonkeyPatch, missing_api: bool
) -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])
    if missing_api:
        surface.song().tracks[0].clip_slots[0].clip.add_new_notes = None
    else:
        monkeypatch.setattr(
            clip_notes_module, "midi_note_specification_class", lambda: _failing_spec_factory
        )

    with pytest.raises((CommandError, ValueError)):
        backend.replace_clip_notes(0, 0, [_note()], None, None, None)

    assert backend.get_clip_notes(0, 0, None, None, None)["note_count"] == 1


def test_replace_arrangement_notes_keeps_the_old_notes_when_specs_fail(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    backend = LiveBackend(_SurfaceStub())
    backend.arrangement_clip_create(0, 0.0, 4.0, None, [_note()])
    monkeypatch.setattr(
        clip_notes_module, "midi_note_specification_class", lambda: _failing_spec_factory
    )

    with pytest.raises(ValueError):
        backend.arrangement_clip_notes_replace(0, 0, [_note()], None, None, None)

    assert backend.arrangement_clip_notes_get(0, 0, None, None, None)["note_count"] == 1


def test_note_replace_with_no_notes_clears_in_one_undo_step() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)
    backend.add_notes_to_clip(0, 0, [_note()])

    def _reject_empty(specs: tuple[Any, ...]) -> None:
        raise AssertionError(f"add_new_notes called with {specs}")

    song.tracks[0].clip_slots[0].clip.add_new_notes = _reject_empty

    assert backend.add_notes_to_clip(0, 0, [])["note_count"] == 0
    replaced = backend.replace_clip_notes(0, 0, [], None, None, None)

    assert (replaced["cleared_count"], replaced["added_count"]) == (1, 0)
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_import_clip_notes_keeps_target_notes_when_they_cannot_be_removed() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    for clip in (0, 1):
        backend.create_clip(0, clip, 4.0)
        backend.add_notes_to_clip(0, clip, [{**_note(), "probability": 0.25}])
    source, target = (slot.clip for slot in surface.song().tracks[0].clip_slots)
    browser = backend.context.services.browser

    target.remove_notes_by_id = None
    with pytest.raises(CommandError):
        browser._import_clip_notes(source_clip=source, target_clip=target, notes_mode="replace")
    assert len(target._notes) == 1

    del target.remove_notes_by_id
    browser._import_clip_notes(source_clip=source, target_clip=target, notes_mode="replace")
    assert [note.probability for note in target._notes] == [0.25]


def test_arrangement_from_session_checks_every_scene_first_and_is_one_undo_step() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)

    for bad_scene in ({"scene": 99, "duration_beats": 4.0}, {"scene": 1, "duration_beats": 0}):
        with pytest.raises(CommandError):
            backend.arrangement_from_session([{"scene": 0, "duration_beats": 4.0}, bad_scene])
        assert song.tracks[0].arrangement_clips == []

    backend.arrangement_from_session([{"scene": 0, "duration_beats": 4.0}])
    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_locator_changes_are_rejected_while_playing() -> None:
    backend, song = _locator_backend(_CuePoint(8.0, "Drop"))
    song.is_playing = True

    for steps in (backend.locator_add(16.0, "New"), backend.locator_delete(0)):
        with pytest.raises(CommandError) as exc_info:
            _run(steps)
        assert exc_info.value.code == "INVALID_ARGUMENT"
        assert "playing" in exc_info.value.message
    assert [cue.time for cue in song.cue_points] == [8.0]
    assert song.current_song_time == 4.0

    # Renaming an existing locator does not touch the playhead.
    assert _run(backend.locator_add(8.0, "Renamed"))["name"] == "Renamed"


def test_locator_add_stops_when_playback_starts_during_the_settle_ticks() -> None:
    backend, song = _locator_backend()
    steps = backend.locator_add(16.0, "New")
    next(steps)
    song.is_playing = True

    with pytest.raises(CommandError):
        _run(steps)
    assert song.cue_points == []


def test_load_drum_kit_rejects_a_bad_kit_before_loading_the_rack() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    device_count = len(surface.song().tracks[0].devices)

    for kit in (
        {"kit_uri": "kit:gone", "kit_path": None},
        {"kit_uri": "folder:kits", "kit_path": None},
        {"kit_uri": None, "kit_path": "drums/Kits"},
    ):
        with pytest.raises(CommandError):
            backend.load_drum_kit(0, "rack:drums", **kit)
    assert len(surface.song().tracks[0].devices) == device_count


@pytest.mark.parametrize(
    ("track", "clip_slot"), [(0, 9), (-1, None), (("return", 0), None)], ids=str
)
def test_load_onto_a_new_track_validates_before_creating_it(
    track: Any, clip_slot: int | None
) -> None:
    surface = _SurfaceStub()
    track_count = len(surface.song().tracks)

    with pytest.raises(CommandError) as exc_info:
        LiveBackend(surface).load_instrument_or_effect(
            track, "inst:synth", None, target_track_mode="new", clip_slot=clip_slot
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert len(surface.song().tracks) == track_count


def test_load_with_a_bad_clip_slot_leaves_the_selection_alone() -> None:
    surface = _SurfaceStub()
    song = surface.song()

    with pytest.raises(CommandError):
        LiveBackend(surface).load_instrument_or_effect(1, "inst:synth", None, clip_slot=9)

    assert song.view.selected_track is song.tracks[0]


def test_arrangement_clip_create_validates_before_changing_the_view() -> None:
    surface = _SurfaceStub()
    focused: list[str] = []
    surface.application().view.focus_view = focused.append

    with pytest.raises(CommandError):
        LiveBackend(surface).arrangement_clip_create(0, 0.0, 4.0, "/tmp/a.wav")

    assert focused == []


@pytest.mark.parametrize("value", [-0.1, 1.1])
def test_device_parameter_set_rejects_values_outside_the_range(value: float) -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)

    with pytest.raises(CommandError) as exc_info:
        backend.set_device_parameter(0, 0, 0, value)
    assert exc_info.value.code == "INVALID_ARGUMENT"
    with pytest.raises(CommandError):
        backend.context.services.devices._set_master_parameter(0, 0, value)

    assert song.tracks[0].devices[0].parameters[0].value == 0.0
    assert song.master_track.devices[0].parameters[0].value == 0.0


def test_rack_variation_validates_the_action_before_selecting() -> None:
    surface = _SurfaceStub()
    rack = _DrumRack()
    rack.variation_count = 2  # type: ignore[attr-defined]
    rack.selected_variation_index = 0  # type: ignore[attr-defined]
    surface.song().tracks[0].devices[0] = rack  # type: ignore[call-overload]

    with pytest.raises(CommandError):
        LiveBackend(surface).rack_variation(0, 0, "explode", 1)

    assert rack.selected_variation_index == 0  # type: ignore[attr-defined]


def test_view_select_resolves_every_target_before_selecting() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    before = (song.view.selected_track, song.view.selected_scene)
    backend = LiveBackend(surface)

    for args in ((99, 1, None, None), (1, 1, 99, None), (1, 1, None, 99), (None, None, 0, None)):
        with pytest.raises(CommandError):
            backend.view_select(*args)

    assert (song.view.selected_track, song.view.selected_scene) == before


def test_clip_envelope_set_checks_an_existing_envelope_before_clearing_it() -> None:
    surface = _SurfaceStub()
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)
    clip = surface.song().tracks[0].clip_slots[0].clip
    cleared: list[Any] = []
    clip.automation_envelope = lambda _parameter: object()  # no create_event API
    clip.clear_envelope = cleared.append
    clip.create_automation_envelope = lambda _parameter: None
    point = [{"time": 0.0, "value": 0.5}]

    with pytest.raises(CommandError):
        backend.clip_envelope_set(0, 0, 0, 0, point, "replace")
    assert cleared == []

    # With no envelope to inspect, a failed write can still be reverted with one undo.
    clip.automation_envelope = lambda _parameter: None
    with pytest.raises(CommandError):
        backend.clip_envelope_set(0, 0, 0, 0, point, "replace")
    assert surface.song().undo_steps_begun == surface.song().undo_steps_ended == 1


def test_device_type_detection_prefers_the_class_over_a_renamed_device() -> None:
    renamed_effect = _Device("My Limiter", "Reverb", [], class_display_name="Reverb")
    renamed_synth = _Device("Drift copy", "InstrumentVector", [], class_display_name="Wavetable")

    assert detect_effect_type(renamed_effect) == "reverb"
    assert detect_synth_type(renamed_synth) == "wavetable"
    assert detect_synth_type(_Device("Meld", "PluginDevice", [])) == "meld"


def test_browser_search_cache_drops_the_least_recently_used_path(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(browser_search_index_module, "_MAX_CACHED_SEARCH_INDEXES", 2)
    backend = LiveBackend(_SurfaceStub())

    for path in ("drums", "sounds", "drums", "instruments"):
        backend.search_browser_items("a", path, "all", 10, 0, False, False)

    assert list(backend.context._browser_search_index_cache) == ["path:drums", "path:instruments"]


def test_undo_steps_do_not_nest_and_respect_one_the_user_opened() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    backend = LiveBackend(surface)
    backend.create_clip(0, 0, 4.0)

    with backend.undo_step():
        backend.replace_clip_notes(0, 0, [_note()], None, None, None)
        assert (song.undo_steps_begun, song.undo_steps_ended) == (1, 0)
    assert song.undo_steps_ended == 1

    backend.song_undo_step("begin")
    backend.replace_clip_notes(0, 0, [_note()], None, None, None)
    assert (song.undo_steps_begun, song.undo_steps_ended) == (2, 1)
    backend.song_undo_step("end")
    backend.replace_clip_notes(0, 0, [_note()], None, None, None)
    assert (song.undo_steps_begun, song.undo_steps_ended) == (3, 3)


def test_clip_gain_search_is_one_undo_step() -> None:
    surface = _SurfaceStub()
    song = surface.song()
    song.tracks[1].clip_slots[0].create_audio_clip("/tmp/loop.wav")

    LiveBackend(surface).clip_gain_set(1, 0, -6.0)

    assert song.undo_steps_begun == song.undo_steps_ended == 1


def test_device_parameter_set_accepts_a_rounded_float32_bound() -> None:
    surface = _SurfaceStub()
    float32_max = 0.949999988079071
    parameter = _Parameter("Gain", 0.0, max=float32_max)
    surface.song().tracks[0].devices[0].parameters[0] = parameter
    backend = LiveBackend(surface)

    backend.set_device_parameter(0, 0, 0, 0.95)
    assert parameter.value == float32_max

    with pytest.raises(CommandError):
        backend.set_device_parameter(0, 0, 0, 0.9501)
