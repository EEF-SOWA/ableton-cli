from __future__ import annotations

from typing import Any

import pytest

from ableton_cli.capture import capture_direct, capture_session
from ableton_cli.errors import AppError, ErrorCode


class _FakeCaptureClient:
    def __init__(
        self,
        *,
        is_audio_track: bool = True,
        current_routing_type: str = "Resampling",
        available_routing_types: list[str] | None = None,
        available_routing_channels: list[str] | None = None,
        tempo: float = 120.0,
        signature: tuple[int, int] = (4, 4),
        file_path: str | None = "/tmp/capture/Track 1.wav",
        stop_beat: float = 0.0,
    ) -> None:
        self.calls: list[tuple[str, Any]] = []
        self._is_audio_track = is_audio_track
        self._current_routing_type = current_routing_type
        self._available_routing_types = available_routing_types or ["Resampling", "Ext. In"]
        self._available_routing_channels = available_routing_channels or ["1/2"]
        self._tempo = tempo
        self._signature = signature
        self._file_path = file_path
        self._stop_beat = stop_beat
        self._stopped = False

    def get_track_info(self, track_ref):  # noqa: ANN001, ANN201
        self.calls.append(("get_track_info", track_ref))
        return {"is_audio_track": self._is_audio_track, "is_midi_track": not self._is_audio_track}

    def track_routing_input_get(self, track_ref):  # noqa: ANN001, ANN201
        self.calls.append(("track_routing_input_get", track_ref))
        return {
            "current": {"type": self._current_routing_type, "channel": "1/2"},
            "available": {
                "types": self._available_routing_types,
                "channels": self._available_routing_channels,
            },
        }

    def track_routing_input_set(self, track_ref, routing_type, routing_channel):  # noqa: ANN001, ANN201
        self.calls.append(("track_routing_input_set", track_ref, routing_type, routing_channel))
        self._current_routing_type = routing_type
        return {"track": track_ref, "type": routing_type, "channel": routing_channel}

    def track_arm_set(self, track_ref, value):  # noqa: ANN001, ANN201
        self.calls.append(("track_arm_set", track_ref, value))
        return {"track": track_ref, "arm": value}

    def transport_position_set(self, beats):  # noqa: ANN001, ANN201
        self.calls.append(("transport_position_set", beats))
        return {"beats": beats}

    def fire_clip(self, track, clip):  # noqa: ANN001, ANN201
        self.calls.append(("fire_clip", track, clip))
        return {"track": track, "clip": clip, "fired": True}

    def transport_play(self):  # noqa: ANN201
        self.calls.append(("transport_play",))
        return {"playing": True}

    def song_info(self):  # noqa: ANN201
        self.calls.append(("song_info",))
        numerator, denominator = self._signature
        return {
            "tempo": self._tempo,
            "is_playing": not self._stopped,
            "current_time": self._stop_beat if self._stopped else 0.0,
            "signature": {"numerator": numerator, "denominator": denominator},
        }

    def stop_clip(self, track, clip):  # noqa: ANN001, ANN201
        self.calls.append(("stop_clip", track, clip))
        return {"track": track, "clip": clip, "stopped": True}

    def transport_stop(self):  # noqa: ANN201
        self.calls.append(("transport_stop",))
        self._stopped = True
        return {"playing": False}

    def clip_file_path_get(self, track, clip):  # noqa: ANN001, ANN201
        self.calls.append(("clip_file_path_get", track, clip))
        return {"track": track, "clip": clip, "file_path": self._file_path}


def _recorded_from(start: float, *, stop_beat: float, tempo: float = 120.0):  # noqa: ANN202
    """A file-duration reader whose recording began at ``start`` and ended at ``stop_beat``."""
    return lambda _path: (stop_beat - start) * 60.0 / tempo


def _client_recording_from(start: float, **kwargs):  # noqa: ANN003, ANN202
    stop_beat = start + 64.0
    return _FakeCaptureClient(stop_beat=stop_beat, **kwargs), _recorded_from(
        start, stop_beat=stop_beat, tempo=kwargs.get("tempo", 120.0)
    )


def _waits(recorder: list[float]):  # noqa: ANN201
    def _wait(seconds: float) -> None:
        recorder.append(seconds)

    return _wait


def test_capture_session_call_sequence_and_wait_duration() -> None:
    client, recorded_seconds = _client_recording_from(32.0, tempo=120.0)
    waits: list[float] = []

    result = capture_session(
        client,
        track=0,
        slot=0,
        bars=8,
        start=32.0,
        wait_fn=_waits(waits),
        recorded_seconds_fn=recorded_seconds,
    )

    call_names = [call[0] for call in client.calls]
    assert call_names == [
        "get_track_info",
        "track_routing_input_get",
        "song_info",
        "track_arm_set",
        "transport_play",
        "transport_position_set",
        "fire_clip",
        "stop_clip",
        "transport_stop",
        "song_info",
        "clip_file_path_get",
        "track_arm_set",
    ]
    assert client.calls[-1] == ("track_arm_set", {"mode": "index", "index": 0}, False)
    # One bar of pre-roll plus the 8 captured bars, at 2 s per bar.
    assert waits == [2.0 + 16.0 + 1.0]
    assert result["wait_seconds"] == 16.0
    assert result["file_path"] == "/tmp/capture/Track 1.wav"
    assert result["tempo"] == 120.0
    assert result["recorded_start_beat"] == 32.0


@pytest.mark.parametrize(("signature", "pre_roll_beat"), [((4, 4), 28.0), ((3, 4), 29.0)])
def test_capture_session_moves_the_playhead_one_bar_before_start_while_playing(
    signature: tuple[int, int], pre_roll_beat: float
) -> None:
    # Live ignores a playhead moved while stopped, and firing a clip from a stopped
    # transport restarts the song at 0, so the playhead moves after playback starts.
    # The clip fires one bar early so launch quantization starts recording at start.
    client, recorded_seconds = _client_recording_from(32.0, signature=signature)

    capture_session(
        client,
        track=0,
        slot=0,
        bars=1,
        start=32.0,
        wait_fn=lambda _seconds: None,
        recorded_seconds_fn=recorded_seconds,
    )

    names = [call[0] for call in client.calls]
    assert names.index("transport_play") < names.index("transport_position_set")
    assert names.index("transport_position_set") < names.index("fire_clip")
    assert ("transport_position_set", pre_roll_beat) in client.calls


def test_capture_session_needs_one_bar_of_pre_roll_before_start() -> None:
    client = _FakeCaptureClient()

    with pytest.raises(AppError) as excinfo:
        capture_session(client, track=0, slot=0, bars=1, start=2.0, wait_fn=lambda _s: None)

    assert excinfo.value.details["step"] == "validate_start"
    assert "transport_play" not in [call[0] for call in client.calls]


def test_interrupted_capture_stops_the_clip_and_the_transport() -> None:
    client, recorded_seconds = _client_recording_from(32.0, tempo=120.0)

    def _interrupt(_seconds: float) -> None:
        raise KeyboardInterrupt

    with pytest.raises(KeyboardInterrupt):
        capture_session(
            client,
            track=0,
            slot=0,
            bars=8,
            start=32.0,
            wait_fn=_interrupt,
            recorded_seconds_fn=recorded_seconds,
        )

    assert [call[0] for call in client.calls][-3:] == [
        "stop_clip",
        "transport_stop",
        "track_arm_set",
    ]


def test_interrupt_during_transport_play_still_stops_the_transport() -> None:
    class _InterruptingClient(_FakeCaptureClient):
        def transport_play(self):  # noqa: ANN201
            self.calls.append(("transport_play",))
            raise KeyboardInterrupt

    client = _InterruptingClient()

    with pytest.raises(KeyboardInterrupt):
        capture_session(client, track=0, slot=0, bars=8, start=32.0, wait_fn=lambda _s: None)

    assert [call[0] for call in client.calls][-2:] == ["transport_stop", "track_arm_set"]


def test_interrupt_before_the_clip_fires_still_stops_the_transport() -> None:
    class _InterruptingClient(_FakeCaptureClient):
        def transport_position_set(self, beats):  # noqa: ANN001, ANN201
            self.calls.append(("transport_position_set", beats))
            raise KeyboardInterrupt

    client = _InterruptingClient()

    with pytest.raises(KeyboardInterrupt):
        capture_session(client, track=0, slot=0, bars=8, start=32.0, wait_fn=lambda _s: None)

    names = [call[0] for call in client.calls]
    assert "stop_clip" not in names
    assert names[-2:] == ["transport_stop", "track_arm_set"]


def test_interrupted_capture_stops_the_transport_when_the_clip_is_gone() -> None:
    # A queued launch may not have created the clip yet, so stop_clip can fail.
    class _MissingClipClient(_FakeCaptureClient):
        def stop_clip(self, track, clip):  # noqa: ANN001, ANN201
            self.calls.append(("stop_clip", track, clip))
            raise AppError(
                error_code=ErrorCode.INVALID_ARGUMENT,
                message="No clip in slot",
                hint="Create a clip in the target slot before stopping.",
            )

    client = _MissingClipClient()

    def _interrupt(_seconds: float) -> None:
        raise KeyboardInterrupt

    with pytest.raises(KeyboardInterrupt):
        capture_session(client, track=0, slot=0, bars=8, start=32.0, wait_fn=_interrupt)

    names = [call[0] for call in client.calls]
    assert names[-3:] == [
        "stop_clip",
        "transport_stop",
        "track_arm_set",
    ]


def test_capture_session_fails_when_recording_did_not_begin_at_start() -> None:
    # Recording began a bar late (e.g. launch quantization set to 2 bars).
    client = _FakeCaptureClient(stop_beat=100.0)

    with pytest.raises(AppError) as excinfo:
        capture_session(
            client,
            track=0,
            slot=0,
            bars=1,
            start=32.0,
            wait_fn=lambda _s: None,
            recorded_seconds_fn=_recorded_from(36.0, stop_beat=100.0),
        )

    assert excinfo.value.details["step"] == "verify_recorded_start"
    assert excinfo.value.details["recorded_start_beat"] == 36.0
    assert excinfo.value.details["requested_start_beat"] == 32.0


def test_capture_session_sets_routing_when_flag_passed() -> None:
    client, recorded_seconds = _client_recording_from(4.0, current_routing_type="Ext. In")

    capture_session(
        client,
        track=0,
        slot=0,
        bars=1,
        start=4.0,
        set_routing=True,
        wait_fn=lambda _seconds: None,
        recorded_seconds_fn=recorded_seconds,
    )

    set_calls = [call for call in client.calls if call[0] == "track_routing_input_set"]
    assert len(set_calls) == 1
    assert set_calls[0][2] == "Resampling"
    # Channel must be omitted: valid channels change with the routing type,
    # so Live's auto-selected default is the only correct choice.
    assert set_calls[0][3] is None


def test_capture_session_rejects_non_audio_track() -> None:
    client = _FakeCaptureClient(is_audio_track=False)

    with pytest.raises(AppError) as excinfo:
        capture_session(client, track=0, slot=0, bars=1, start=4.0, wait_fn=lambda _seconds: None)

    assert excinfo.value.details["step"] == "validate_track_is_audio"


def test_capture_session_rejects_wrong_routing_without_set_routing_flag() -> None:
    client = _FakeCaptureClient(current_routing_type="Ext. In")

    with pytest.raises(AppError) as excinfo:
        capture_session(client, track=0, slot=0, bars=1, start=4.0, wait_fn=lambda _seconds: None)

    assert excinfo.value.details["step"] == "check_routing"


def test_capture_session_rejects_resampling_unavailable() -> None:
    client = _FakeCaptureClient(
        current_routing_type="Ext. In",
        available_routing_types=["Ext. In"],
    )

    with pytest.raises(AppError) as excinfo:
        capture_session(
            client,
            track=0,
            slot=0,
            bars=1,
            start=4.0,
            set_routing=True,
            wait_fn=lambda _seconds: None,
        )

    assert excinfo.value.details["step"] == "set_routing"


def test_capture_session_rejects_no_recorded_file_path() -> None:
    client = _FakeCaptureClient(file_path=None)

    with pytest.raises(AppError) as excinfo:
        capture_session(client, track=0, slot=0, bars=1, start=4.0, wait_fn=lambda _seconds: None)

    assert excinfo.value.details["step"] == "read_file_path"


def test_capture_session_rejects_non_positive_bars() -> None:
    client = _FakeCaptureClient()

    with pytest.raises(AppError) as excinfo:
        capture_session(client, track=0, slot=0, bars=0, start=4.0, wait_fn=lambda _seconds: None)

    assert excinfo.value.details["step"] == "validate_bars"


def test_capture_session_qa_project_invokes_mastering_qa(monkeypatch) -> None:
    import ableton_cli.capture as capture_module

    qa_calls: list[tuple[str, str]] = []
    monkeypatch.setattr(
        capture_module,
        "run_mastering_qa",
        lambda project, *, render: qa_calls.append((project, render)) or {"ok": True},
    )
    client, recorded_seconds = _client_recording_from(4.0)

    result = capture_session(
        client,
        track=0,
        slot=0,
        bars=1,
        start=4.0,
        qa_project="./proj/x.json",
        wait_fn=lambda _seconds: None,
        recorded_seconds_fn=recorded_seconds,
    )

    assert qa_calls == [("./proj/x.json", "/tmp/capture/Track 1.wav")]
    assert result["qa"] == {"ok": True}


class _FakeDirectClient(_FakeCaptureClient):
    """A set with tracks Vox and Keys; capture_direct adds and deletes track 2."""

    def __init__(self, *, input_types: list[str] | None = None, **kwargs) -> None:  # noqa: ANN003
        super().__init__(
            available_routing_types=input_types or ["Ext. In", "Resampling", "Vox", "Keys"],
            **kwargs,
        )

    def tracks_list(self):  # noqa: ANN201
        return {"tracks": [{"index": 0, "name": "Vox"}, {"index": 1, "name": "Keys"}]}

    def create_audio_track(self, index=-1):  # noqa: ANN001, ANN201
        self.calls.append(("create_audio_track", index))
        return {"index": 2, "name": "Audio", "kind": "audio"}

    def track_volume_set(self, track_ref, value):  # noqa: ANN001, ANN201
        self.calls.append(("track_volume_set", track_ref, value))
        return {"track": track_ref, "volume": value}

    def tracks_delete(self, track):  # noqa: ANN001, ANN201
        self.calls.append(("tracks_delete", track))
        return {"deleted": track}


def _direct(client: _FakeDirectClient, recorded_seconds=None, **kwargs):  # noqa: ANN001, ANN003, ANN202
    options = {"track": 0, "tap": "post-fx", "bars": 4, "start": 96.0, **kwargs}
    return capture_direct(
        client,
        wait_fn=lambda _seconds: None,
        recorded_seconds_fn=recorded_seconds or _recorded_from(96.0, stop_beat=112.0),
        **options,
    )


def test_capture_direct_routes_the_source_track_at_the_tap_and_deletes_the_track() -> None:
    client = _FakeDirectClient(stop_beat=112.0)

    result = _direct(client, tap="pre-fx")

    temporary = {"mode": "index", "index": 2}
    assert ("track_routing_input_set", temporary, "Vox", "Pre FX") in client.calls
    assert ("fire_clip", 2, 0) in client.calls
    assert ("transport_position_set", 92.0) in client.calls
    assert client.calls[-2:] == [("track_arm_set", temporary, False), ("tracks_delete", 2)]
    assert result == {
        "file_path": "/tmp/capture/Track 1.wav",
        "source_track": {"index": 0, "name": "Vox"},
        "tap": "pre-fx",
        "start_beat": 96.0,
    }


def test_capture_direct_reports_the_bar_the_recording_actually_began_on() -> None:
    # Launch quantization held the recording a bar: it began at 100, not 96.
    client = _FakeDirectClient(stop_beat=116.0)

    result = _direct(client, recorded_seconds=_recorded_from(100.02, stop_beat=116.0))

    assert result["start_beat"] == 100.0


def test_capture_direct_accepts_a_numbered_input_type_label() -> None:
    client = _FakeDirectClient(stop_beat=112.0, input_types=["Ext. In", "1-Vox", "2-Keys"])

    _direct(client, tap="post-mixer")

    assert ("track_routing_input_set", {"mode": "index", "index": 2}, "1-Vox", "Post Mixer") in (
        client.calls
    )


def test_capture_direct_disarms_and_deletes_the_temporary_track_when_recording_fails() -> None:
    client = _FakeDirectClient(file_path=None)

    with pytest.raises(AppError) as excinfo:
        _direct(client)

    assert excinfo.value.details["step"] == "read_file_path"
    assert client.calls[-2:] == [
        ("track_arm_set", {"mode": "index", "index": 2}, False),
        ("tracks_delete", 2),
    ]


def test_capture_direct_deletes_the_temporary_track_when_the_source_is_not_an_input() -> None:
    client = _FakeDirectClient(input_types=["Ext. In", "Keys"])

    with pytest.raises(AppError) as excinfo:
        _direct(client)

    assert excinfo.value.details["step"] == "set_routing"
    assert ("tracks_delete", 2) in client.calls
    assert "fire_clip" not in [call[0] for call in client.calls]


@pytest.mark.parametrize(
    ("kwargs", "step"),
    [
        ({"tap": "post-fader"}, "validate_tap"),
        ({"bars": 0}, "validate_bars"),
        ({"track": 5}, "validate_tracks"),
    ],
)
def test_capture_direct_validates_before_creating_a_track(kwargs, step: str) -> None:  # noqa: ANN001
    client = _FakeDirectClient()

    with pytest.raises(AppError) as excinfo:
        _direct(client, **kwargs)

    assert excinfo.value.details["step"] == step
    assert "create_audio_track" not in [call[0] for call in client.calls]


def test_session_capture_direct_is_blocked_in_read_only_mode(runner, cli_app) -> None:  # noqa: ANN001
    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "--read-only",
            "session",
            "capture-direct",
            "--track-index",
            "0",
            "--bars",
            "4",
            "--start",
            "8",
        ],
    )

    assert result.exit_code == 20, result.stdout
    assert '"code": "READ_ONLY_VIOLATION"' in result.stdout


def test_capture_session_names_the_file_when_reading_or_qa_fails(monkeypatch) -> None:  # noqa: ANN001
    import ableton_cli.capture as capture_module

    def _fail(*_args, **_kwargs):  # noqa: ANN002, ANN003, ANN202
        raise AppError(error_code=ErrorCode.INVALID_ARGUMENT, message="bad")

    options = {"track": 0, "slot": 0, "bars": 1, "start": 4.0, "wait_fn": lambda _s: None}
    client = _FakeCaptureClient()
    with pytest.raises(AppError) as excinfo:
        capture_session(client, recorded_seconds_fn=_fail, **options)
    assert excinfo.value.details["file_path"] == "/tmp/capture/Track 1.wav"
    assert client.calls[-1] == ("track_arm_set", {"mode": "index", "index": 0}, False)

    monkeypatch.setattr(capture_module, "run_mastering_qa", _fail)
    client, recorded_seconds = _client_recording_from(4.0)
    with pytest.raises(AppError) as excinfo:
        capture_session(client, recorded_seconds_fn=recorded_seconds, qa_project="p", **options)
    assert excinfo.value.details["file_path"] == "/tmp/capture/Track 1.wav"


def test_capture_direct_names_the_file_when_cleanup_fails() -> None:
    class _Client(_FakeDirectClient):
        def tracks_delete(self, track):  # noqa: ANN001, ANN201
            raise AppError(error_code=ErrorCode.TIMEOUT, message="busy")

    with pytest.raises(AppError) as excinfo:
        _direct(_Client(stop_beat=112.0))
    assert excinfo.value.details["file_path"] == "/tmp/capture/Track 1.wav"


def test_capture_session_leaves_arm_alone_when_validation_fails() -> None:
    client = _FakeCaptureClient()
    with pytest.raises(AppError):
        capture_session(client, track=0, slot=0, bars=1, start=2.0, wait_fn=lambda _s: None)
    assert "track_arm_set" not in [call[0] for call in client.calls]


def test_capture_session_restores_an_armed_track() -> None:
    class _ArmedClient(_FakeCaptureClient):
        def get_track_info(self, track_ref):  # noqa: ANN001, ANN201
            return {**super().get_track_info(track_ref), "arm": True}

    client = _ArmedClient(stop_beat=20.0)
    capture_session(
        client,
        track=0,
        slot=0,
        bars=1,
        start=4.0,
        wait_fn=lambda _s: None,
        recorded_seconds_fn=_recorded_from(4.0, stop_beat=20.0),
    )
    arm_values = [call[2] for call in client.calls if call[0] == "track_arm_set"]
    assert arm_values == [True, True]
