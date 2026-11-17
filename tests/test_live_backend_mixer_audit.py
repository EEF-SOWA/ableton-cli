from __future__ import annotations

from dataclasses import dataclass, field

from remote_script.AbletonCliRemote.live_backend import LiveBackend


@dataclass(slots=True)
class _Value:
    value: float


@dataclass(slots=True)
class _Send:
    value: float
    name: str = "Send"


@dataclass(slots=True)
class _Mixer:
    volume: _Value
    panning: _Value
    sends: list[_Send] = field(default_factory=list)


@dataclass(slots=True)
class _Track:
    name: str
    volume: float = 0.85
    panning: float = 0.0
    mute: bool = False
    solo: bool = False
    sends: list[_Send] = field(default_factory=list)
    devices: list[object] = field(default_factory=list)
    is_foldable: bool = False
    output_routing_type: str = "Master"
    output_routing_channel: str = "1/2"
    available_output_routing_types: list[str] = field(default_factory=lambda: ["Master"])
    available_output_routing_channels: list[str] = field(default_factory=lambda: ["1/2"])

    @property
    def mixer_device(self) -> _Mixer:
        return _Mixer(
            volume=_Value(self.volume),
            panning=_Value(self.panning),
            sends=list(self.sends),
        )


class _Song:
    def __init__(self) -> None:
        self.tracks = [
            _Track(
                name="Bass",
                volume=0.95,
                sends=[_Send(0.3, "Reverb"), _Send(0.0, "Delay")],
                devices=[object(), object()],
            ),
            _Track(name="Pad", solo=True),
        ]
        self.return_tracks = [
            _Track(name="Reverb", volume=0.8),
            _Track(name="Delay"),
        ]
        self.master_track = _Track(name="Master", volume=0.9)


class _Surface:
    def __init__(self) -> None:
        self._song = _Song()

    def song(self) -> _Song:
        return self._song


def test_mixer_audit_snapshots_every_fader_in_one_call() -> None:
    backend = LiveBackend(_Surface())

    result = backend.mixer_audit()

    assert result["master"] == {"volume": 0.9, "panning": 0.0}
    assert [track["name"] for track in result["tracks"]] == ["Bass", "Pad"]
    bass = result["tracks"][0]
    assert bass["index"] == 0
    assert bass["kind"] == "track"
    assert bass["volume"] == 0.95
    assert bass["solo"] is False
    assert bass["device_count"] == 2
    assert bass["stable_ref"].startswith("track:")
    assert bass["sends"] == [
        {"index": 0, "name": "Reverb", "value": 0.3},
        {"index": 1, "name": "Delay", "value": 0.0},
    ]
    assert bass["output"] == {"type": "Master", "channel": "1/2"}
    assert result["tracks"][1]["solo"] is True


def test_mixer_audit_lists_return_tracks_with_their_kind() -> None:
    backend = LiveBackend(_Surface())

    result = backend.mixer_audit()

    assert [track["kind"] for track in result["return_tracks"]] == ["return", "return"]
    assert [track["name"] for track in result["return_tracks"]] == ["Reverb", "Delay"]
    assert result["return_tracks"][0]["volume"] == 0.8


def test_mixer_audit_marks_group_tracks() -> None:
    surface = _Surface()
    surface._song.tracks.append(_Track(name="Drums", is_foldable=True))
    backend = LiveBackend(surface)

    result = backend.mixer_audit()

    assert result["tracks"][-1]["is_group"] is True
    assert result["tracks"][0]["is_group"] is False
