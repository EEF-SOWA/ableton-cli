"""Session capture workflow: compose existing primitives (routing, arm,
record, transport) into one "hear what you composed" command.

``capture_tracks`` repeats that capture once per track with the track soloed,
into a temporary audio track. It records the MAIN output, so each file also
holds the track's sends through return tracks (reverb, delay), the main fader
and the main devices. Every solo, temporary track, and bypassed main device it
touches is restored even when a capture fails.

``capture_direct`` records one track's own signal instead: a temporary audio
track takes its input from the source track at a tap point (Pre FX, Post FX,
Post Mixer), so returns and the main output are not in the file.

``capture_session`` takes an injected ``client`` so it is unit-testable
with fakes (see ``tests/test_capture.py``), per the dependency-injection
style used by ``warp_conform.conform_session_clip_warp``. Each step is a
single existing client call; any step failure aborts immediately with the
step name in the error details (no fallback paths, no partial retries).
"""

from __future__ import annotations

import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager, suppress
from typing import Any

from .audio_analysis.io import wav_duration_sec
from .errors import AppError, ErrorCode, ExitCode
from .remix.mastering import run_mastering_qa

_WAIT_PAD_SECONDS = 1.0
# Commands reach Live a fraction of a beat apart, so the measured start is never exact.
_RECORDED_START_TOLERANCE_BEATS = 0.5


def _invalid_argument(message: str, hint: str, *, step: str, **details: Any) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
        details={"step": step, **details},
    )


@contextmanager
def _file_path_in_errors(file_path: str | None) -> Iterator[None]:
    """Name the finished recording in any error raised here, so it is not lost."""
    try:
        yield
    except AppError as error:
        if file_path is not None:
            error.details = {**(error.details or {}), "file_path": file_path}
        raise


def capture_session(
    client: Any,
    *,
    track: int,
    slot: int,
    bars: float,
    start: float,
    set_routing: bool = False,
    qa_project: str | None = None,
    wait_fn: Callable[[float], None] | None = None,
    recorded_seconds_fn: Callable[[str], float] | None = None,
) -> dict[str, Any]:
    if wait_fn is None:
        wait_fn = time.sleep
    if recorded_seconds_fn is None:
        recorded_seconds_fn = wav_duration_sec
    if bars <= 0:
        raise _invalid_argument(
            message=f"bars must be > 0, got {bars}",
            hint="Use --bars > 0.",
            step="validate_bars",
        )

    track_ref = {"mode": "index", "index": track}

    track_info = client.get_track_info(track_ref)
    if not bool(track_info.get("is_audio_track")):
        raise _invalid_argument(
            message=f"track {track} is not an audio track",
            hint="Target an audio track for resampling capture.",
            step="validate_track_is_audio",
        )

    routing = client.track_routing_input_get(track_ref)
    current_type = routing.get("current", {}).get("type")
    if current_type != "Resampling":
        if not set_routing:
            raise _invalid_argument(
                message=f"track {track} input routing is {current_type!r}, not 'Resampling'",
                hint=(
                    "Pass --set-routing to set it automatically, or run: "
                    f"ableton-cli track routing input set Resampling <channel> "
                    f"--track-index {track}"
                ),
                step="check_routing",
            )
        available_types = routing.get("available", {}).get("types", [])
        if "Resampling" not in available_types:
            raise _invalid_argument(
                message="'Resampling' is not an available input routing type for this track",
                hint="Resampling routing requires another track/bus to resample from.",
                step="set_routing",
                available_types=available_types,
            )
        # Omit the channel: valid channels change with the routing type, so
        # let Live auto-select its default for Resampling.
        client.track_routing_input_set(track_ref, "Resampling", None)

    recording = _record_into_slot(
        client,
        track=track,
        slot=slot,
        bars=bars,
        start=start,
        wait_fn=wait_fn,
        recorded_seconds_fn=recorded_seconds_fn,
        was_armed=bool(track_info.get("arm")),
    )
    tempo = recording["tempo"]
    wait_seconds = recording["wait_seconds"]
    recorded_start = recording["recorded_start_beat"]
    file_path = recording["file_path"]
    if abs(recorded_start - start) > _RECORDED_START_TOLERANCE_BEATS:
        raise _invalid_argument(
            message=f"recording began at beat {recorded_start}, not at start beat {start}",
            hint="Set Live's global launch quantization to 1 Bar, then capture again.",
            step="verify_recorded_start",
            recorded_start_beat=recorded_start,
            requested_start_beat=start,
            file_path=file_path,
        )

    result: dict[str, Any] = {
        "track": track,
        "slot": slot,
        "bars": bars,
        "tempo": tempo,
        "wait_seconds": wait_seconds,
        "recorded_start_beat": recorded_start,
        "file_path": file_path,
    }

    if qa_project is not None:
        with _file_path_in_errors(file_path):
            result["qa"] = run_mastering_qa(qa_project, render=file_path)

    return result


def _record_into_slot(
    client: Any,
    *,
    track: int,
    slot: int,
    bars: float,
    start: float,
    wait_fn: Callable[[float], None],
    recorded_seconds_fn: Callable[[str], float],
    was_armed: bool = False,
) -> dict[str, Any]:
    """Arm ``track``, record ``bars`` into ``slot`` from ``start``, and measure where it began.

    The track goes back to ``was_armed`` afterwards.
    """
    track_ref = {"mode": "index", "index": track}
    song = client.song_info()
    tempo = float(song.get("tempo", 0.0))
    if tempo <= 0:
        raise _invalid_argument(
            message=f"invalid tempo read from song info: {tempo}",
            hint="Ensure Ableton Live reports a valid tempo before capturing.",
            step="read_tempo",
        )
    signature = song.get("signature", {})
    beats_per_bar = (
        float(signature.get("numerator", 4)) * 4.0 / float(signature.get("denominator", 4))
    )
    if start < beats_per_bar:
        raise _invalid_argument(
            message=f"start must leave one bar of pre-roll, got {start} beats",
            hint=f"Use --start >= {beats_per_bar:g} (one bar); recording begins exactly there.",
            step="validate_start",
        )

    try:
        client.track_arm_set(track_ref, True)
        recording = _record_armed(
            client,
            track=track,
            slot=slot,
            bars=bars,
            start=start,
            tempo=tempo,
            beats_per_bar=beats_per_bar,
            wait_fn=wait_fn,
            recorded_seconds_fn=recorded_seconds_fn,
        )
    except BaseException:
        with suppress(AppError):  # the original error matters more
            client.track_arm_set(track_ref, was_armed)
        raise
    with _file_path_in_errors(recording["file_path"]):
        client.track_arm_set(track_ref, was_armed)
    return recording


def _record_armed(
    client: Any,
    *,
    track: int,
    slot: int,
    bars: float,
    start: float,
    tempo: float,
    beats_per_bar: float,
    wait_fn: Callable[[float], None],
    recorded_seconds_fn: Callable[[str], float],
) -> dict[str, Any]:
    # Live ignores a playhead moved while stopped, and firing a clip from a stopped
    # transport restarts the song at 0. So start playback, then move the playhead one
    # bar before start and fire: launch quantization begins the recording at start.
    fired = False
    try:
        client.transport_play()
        client.transport_position_set(start - beats_per_bar)
        client.fire_clip(track, slot)
        fired = True

        seconds_per_bar = beats_per_bar * 60.0 / tempo
        wait_seconds = bars * seconds_per_bar
        wait_fn(seconds_per_bar + wait_seconds + _WAIT_PAD_SECONDS)
    except BaseException:
        # An interrupt or failure after playback started must not leave Live playing.
        # Cleanup is best effort so the original error survives, and stop_clip can find
        # no clip when the queued launch has not materialized yet.
        try:
            if fired:
                client.stop_clip(track, slot)
        except AppError:
            pass
        try:
            client.transport_stop()
        except AppError:
            pass
        raise
    client.stop_clip(track, slot)
    client.transport_stop()
    stop_beat = float(client.song_info().get("current_time", 0.0))

    file_info = client.clip_file_path_get(track, slot)
    file_path = file_info.get("file_path")
    if not file_path:
        raise _invalid_argument(
            message="Recording produced no file path",
            hint="Confirm the track was armed, its input routed, and recording started.",
            step="read_file_path",
        )

    with _file_path_in_errors(file_path):
        recorded_seconds = recorded_seconds_fn(file_path)
    recorded_start = round(stop_beat - recorded_seconds * tempo / 60.0, 3)
    return {
        "tempo": tempo,
        "beats_per_bar": beats_per_bar,
        "wait_seconds": wait_seconds,
        "recorded_start_beat": recorded_start,
        "file_path": file_path,
    }


_MAIN_TRACK = {"mode": "main"}


def capture_tracks(
    client: Any,
    *,
    tracks: list[int],
    bars: float,
    start: float,
    bypass_main_devices: bool = False,
    wait_fn: Callable[[float], None] | None = None,
) -> dict[str, Any]:
    """Solo each track and record the MAIN output: returns and main devices are included."""
    names = _validate_capture_tracks(client, tracks)
    labels = _track_labels(tracks, names)

    captures: list[dict[str, Any]] = []
    try:
        with _main_devices_bypassed(client, enabled=bypass_main_devices) as bypassed:
            for track in tracks:
                file_path = _capture_soloed(
                    client, track=track, bars=bars, start=start, wait_fn=wait_fn
                )
                captures.append(
                    {
                        "track_index": track,
                        "track_name": names[track],
                        "label": labels[track],
                        "file_path": file_path,
                    }
                )
    except AppError as error:
        if captures:
            error.details = {**error.details, "captures": captures}
        raise

    return {
        "start": start,
        "bars": bars,
        "bypassed_main_devices": bypassed,
        "captures": captures,
    }


def capture_mix(
    client: Any,
    *,
    bars: float,
    start: float,
    bypass_main_devices: bool = False,
    wait_fn: Callable[[float], None] | None = None,
) -> dict[str, Any]:
    """Record the main output once, with every track in it, into one file."""
    soloed = _soloed_track_names(client)
    if soloed:
        raise _invalid_argument(
            message="tracks are already soloed; the mix capture would hear only them",
            hint="Unsolo every track, then run capture-mix again.",
            step="check_solo",
            soloed_tracks=soloed,
        )
    file_path: str | None = None
    try:
        with _main_devices_bypassed(client, enabled=bypass_main_devices) as bypassed:
            file_path = _capture_into_temporary_track(
                client, bars=bars, start=start, wait_fn=wait_fn
            )
    except AppError as error:
        if file_path is not None:
            error.details = {**error.details, "file_path": file_path}
        raise
    return {
        "start": start,
        "bars": bars,
        "bypassed_main_devices": bypassed,
        "file_path": file_path,
    }


#: ``--tap`` value -> Live's input channel label when a track is the input type.
CAPTURE_TAPS = {"pre-fx": "Pre FX", "post-fx": "Post FX", "post-mixer": "Post Mixer"}


def capture_direct(
    client: Any,
    *,
    track: int,
    tap: str,
    bars: float,
    start: float,
    wait_fn: Callable[[float], None] | None = None,
    recorded_seconds_fn: Callable[[str], float] | None = None,
) -> dict[str, Any]:
    """Record one track's own signal at ``tap`` into a temporary audio track, then delete it."""
    if tap not in CAPTURE_TAPS:
        raise _invalid_argument(
            message=f"tap must be one of {', '.join(CAPTURE_TAPS)}, got {tap!r}",
            hint="Use --tap pre-fx, post-fx or post-mixer.",
            step="validate_tap",
        )
    if bars <= 0:
        raise _invalid_argument(
            message=f"bars must be > 0, got {bars}",
            hint="Use --bars > 0.",
            step="validate_bars",
        )
    names = {int(item["index"]): str(item["name"]) for item in client.tracks_list()["tracks"]}
    if track not in names:
        raise _invalid_argument(
            message=f"track index {track} does not exist",
            hint="Use 'tracks list' to find track indexes.",
            step="validate_tracks",
        )
    temporary = int(client.create_audio_track(-1)["index"])
    temporary_ref = {"mode": "index", "index": temporary}
    file_path: str | None = None
    try:
        # Keeps the copy out of the main output while the source is monitored.
        client.track_volume_set(temporary_ref, 0.0)
        source = _input_type_for(client, temporary_ref, track, names[track])
        client.track_routing_input_set(temporary_ref, source, CAPTURE_TAPS[tap])
        recording = _record_into_slot(
            client,
            track=temporary,
            slot=0,
            bars=bars,
            start=start,
            wait_fn=wait_fn or time.sleep,
            recorded_seconds_fn=recorded_seconds_fn or wav_duration_sec,
        )
        file_path = recording["file_path"]
    finally:
        with _file_path_in_errors(file_path):
            client.tracks_delete(temporary)
    beats_per_bar = recording["beats_per_bar"]
    return {
        "file_path": recording["file_path"],
        "source_track": {"index": track, "name": names[track]},
        "tap": tap,
        # Launch quantization starts the recording on a bar line.
        "start_beat": round(recording["recorded_start_beat"] / beats_per_bar) * beats_per_bar,
    }


def _input_type_for(client: Any, temporary_ref: dict[str, Any], track: int, name: str) -> str:
    """The source track's entry in the temporary track's input types."""
    available = client.track_routing_input_get(temporary_ref).get("available", {}).get("types", [])
    # shortcut: matches the plain or "N-Name" label only, extend if Live labels tracks otherwise.
    for candidate in (name, f"{track + 1}-{name}"):
        if available.count(candidate) == 1:
            return candidate
    raise _invalid_argument(
        message=f"track {track} ({name!r}) is not a unique input routing type",
        hint="Give the source track a unique name, then capture again.",
        step="set_routing",
        available_types=available,
    )


@contextmanager
def _main_devices_bypassed(client: Any, *, enabled: bool) -> Iterator[list[int]]:
    """Turn off each active main device for the block, then turn them back on.

    A device is recorded as soon as it is off, so a failure part-way still restores it.
    One device that cannot be turned back on does not stop the others.
    """
    bypassed: list[int] = []
    try:
        if enabled:
            _turn_off_active_main_devices(client, bypassed)
        yield bypassed
    except BaseException as error:
        failures = _turn_on_main_devices(client, bypassed)
        if failures and isinstance(error, AppError):
            error.details = {**error.details, "restore_failures": failures}
        elif failures:
            error.add_note(f"main devices left off: {failures}")
        raise
    failures = _turn_on_main_devices(client, bypassed)
    if failures:
        raise AppError(
            error_code=ErrorCode.INTERNAL_ERROR,
            message=f"{len(failures)} main device(s) could not be turned back on",
            hint="Turn the listed main track devices back on in Live.",
            exit_code=ExitCode.EXECUTION_FAILED,
            details={"step": "restore_main_devices", "restore_failures": failures},
        )


def _turn_on_main_devices(client: Any, indexes: list[int]) -> list[dict[str, Any]]:
    """Turn every listed main device on; returns the ones that failed."""
    failures = []
    for index in indexes:
        try:
            client.device_active_set(_MAIN_TRACK, {"mode": "index", "index": index}, True)
        except AppError as error:
            failures.append({"device_index": index, "error": error.message})
    return failures


def _turn_off_active_main_devices(client: Any, bypassed: list[int]) -> None:
    for device in client.master_devices_list().get("devices", []):
        device_ref = {"mode": "index", "index": device["index"]}
        if client.device_active_get(_MAIN_TRACK, device_ref).get("active"):
            client.device_active_set(_MAIN_TRACK, device_ref, False)
            bypassed.append(device["index"])


def _soloed_track_names(client: Any) -> list[str]:
    """Names of soloed tracks and return tracks; both can narrow what a capture hears."""
    tracks = client.tracks_list().get("tracks", [])
    returns = client.return_tracks_list().get("return_tracks", [])
    return [str(item["name"]) for item in [*tracks, *returns] if item.get("solo")]


def _validate_capture_tracks(client: Any, tracks: list[int]) -> dict[int, str]:
    _require_unique_tracks(tracks)
    listing = client.tracks_list().get("tracks", [])
    names = {int(item["index"]): str(item["name"]) for item in listing}
    for track in tracks:
        if track not in names:
            raise _invalid_argument(
                message=f"track index {track} does not exist",
                hint="Use 'tracks list' to find track indexes.",
                step="validate_tracks",
            )
    soloed = _soloed_track_names(client)
    if soloed:
        raise _invalid_argument(
            message="tracks are already soloed; a solo capture would include them",
            hint="Unsolo every track, then run capture-tracks again.",
            step="check_solo",
            soloed_tracks=soloed,
        )
    return names


def _require_unique_tracks(tracks: list[int]) -> None:
    if not tracks:
        raise _invalid_argument(
            message="capture-tracks needs at least one --track-index",
            hint="Pass --track-index once per track to capture.",
            step="validate_tracks",
        )
    for track in tracks:
        if tracks.count(track) > 1:
            raise _invalid_argument(
                message=f"duplicate track index: {track}",
                hint="Pass each --track-index once.",
                step="validate_tracks",
            )


def _track_labels(tracks: list[int], names: dict[int, str]) -> dict[int, str]:
    chosen = [names[track] for track in tracks]
    return {
        track: names[track] if chosen.count(names[track]) == 1 else f"{track}:{names[track]}"
        for track in tracks
    }


def _capture_soloed(
    client: Any,
    *,
    track: int,
    bars: float,
    start: float,
    wait_fn: Callable[[float], None] | None,
) -> str:
    track_ref = {"mode": "index", "index": track}
    client.track_solo_set(track_ref, True)
    file_path: str | None = None
    try:
        file_path = _capture_into_temporary_track(client, bars=bars, start=start, wait_fn=wait_fn)
    finally:
        with _file_path_in_errors(file_path):
            client.track_solo_set(track_ref, False)
    return file_path


def _capture_into_temporary_track(
    client: Any,
    *,
    bars: float,
    start: float,
    wait_fn: Callable[[float], None] | None,
) -> str:
    temporary = int(client.create_audio_track(-1)["index"])
    file_path: str | None = None
    try:
        # The capture track's own output stays silent so it never feeds the resample.
        client.track_volume_set({"mode": "index", "index": temporary}, 0.0)
        capture = capture_session(
            client,
            track=temporary,
            slot=0,
            bars=bars,
            start=start,
            set_routing=True,
            wait_fn=wait_fn,
        )
        file_path = str(capture["file_path"])
    finally:
        with _file_path_in_errors(file_path):
            client.tracks_delete(temporary)
    return file_path
