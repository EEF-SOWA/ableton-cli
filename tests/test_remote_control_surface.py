from __future__ import annotations

import threading
import time
from collections.abc import Callable
from typing import Any

import pytest

import remote_script.AbletonCliRemote.control_surface as control_surface_module
from remote_script.AbletonCliRemote.remote_config import RemoteConfig
from remote_script.AbletonCliRemote.server import CommandExecutionError


class _CommandServerStub:
    def __init__(
        self,
        host: str,
        port: int,
        command_executor: Callable[[str, dict[str, Any], dict[str, Any]], dict[str, Any]],
        event_subscriber: Callable[[dict[str, Any], dict[str, Any]], Any] | None = None,
        event_unsubscriber: Callable[[Any], None] | None = None,
    ) -> None:
        self.host = host
        self.port = port
        self.command_executor = command_executor
        self.event_subscriber = event_subscriber
        self.event_unsubscriber = event_unsubscriber
        self.started = False
        self.stopped = False

    def start(self) -> None:
        self.started = True

    def stop(self) -> None:
        self.stopped = True


def _make_surface(
    monkeypatch: pytest.MonkeyPatch,
    *,
    remote_config: RemoteConfig | None = None,
) -> control_surface_module.AbletonCliRemoteSurface:
    monkeypatch.setattr(control_surface_module, "AbletonCommandServer", _CommandServerStub)
    monkeypatch.setattr(
        control_surface_module,
        "load_remote_config",
        lambda: remote_config or RemoteConfig(),
    )
    return control_surface_module.AbletonCliRemoteSurface(object())


def _execute(
    surface: control_surface_module.AbletonCliRemoteSurface,
    name: str,
    args: dict[str, Any],
    meta: dict[str, Any],
) -> dict[str, Any]:
    """Run one request on a socket-like thread while this thread plays Live's display ticks."""
    outcome: dict[str, Any] = {}

    def _worker() -> None:
        try:
            outcome["result"] = surface._execute_command_from_server_thread(name, args, meta)
        except Exception as exc:  # noqa: BLE001
            outcome["error"] = exc

    worker = threading.Thread(target=_worker)
    worker.start()
    while worker.is_alive():
        surface.update_display()
        worker.join(timeout=0.001)
    if "error" in outcome:
        raise outcome["error"]
    return outcome["result"]


def test_surface_starts_command_server_with_configured_host_and_port(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    surface = _make_surface(
        monkeypatch,
        remote_config=RemoteConfig(host="0.0.0.0", port=9999, auth_token="secret"),
    )

    try:
        assert surface._command_server.host == "0.0.0.0"
        assert surface._command_server.port == 9999
    finally:
        surface.disconnect()


def test_surface_rejects_command_with_missing_or_wrong_auth_token(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(
        control_surface_module,
        "dispatch_command",
        lambda _backend, name, args: {"handled": name, "args": args},
    )
    surface = _make_surface(
        monkeypatch,
        remote_config=RemoteConfig(host="127.0.0.1", port=8765, auth_token="expected-token"),
    )

    try:
        with pytest.raises(CommandExecutionError) as missing_token:
            surface._execute_command_from_server_thread(
                "song_info",
                {},
                {"request_timeout_ms": 100},
            )
        assert missing_token.value.code == "UNAUTHORIZED"

        with pytest.raises(CommandExecutionError) as wrong_token:
            surface._execute_command_from_server_thread(
                "song_info",
                {},
                {"request_timeout_ms": 100, "auth_token": "wrong-token"},
            )
        assert wrong_token.value.code == "UNAUTHORIZED"
    finally:
        surface.disconnect()


def test_surface_rejects_non_string_auth_token_without_raising_type_error(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(
        control_surface_module,
        "dispatch_command",
        lambda _backend, name, args: {"handled": name, "args": args},
    )
    surface = _make_surface(
        monkeypatch,
        remote_config=RemoteConfig(host="127.0.0.1", port=8765, auth_token="expected-token"),
    )

    try:
        with pytest.raises(CommandExecutionError) as non_string_token:
            surface._execute_command_from_server_thread(
                "song_info",
                {},
                {"request_timeout_ms": 100, "auth_token": 123},
            )
        assert non_string_token.value.code == "UNAUTHORIZED"
    finally:
        surface.disconnect()


def test_surface_allows_command_with_matching_auth_token(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(
        control_surface_module,
        "dispatch_command",
        lambda _backend, name, args: {"handled": name, "args": args},
    )
    surface = _make_surface(
        monkeypatch,
        remote_config=RemoteConfig(host="127.0.0.1", port=8765, auth_token="expected-token"),
    )

    try:
        result = _execute(
            surface,
            "song_info",
            {},
            {"request_timeout_ms": 100, "auth_token": "expected-token"},
        )
    finally:
        surface.disconnect()

    assert result == {"handled": "song_info", "args": {}}


def test_update_display_runs_queued_commands_on_the_main_thread(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    threads: list[threading.Thread] = []

    def _dispatch(_backend: Any, name: str, args: dict[str, Any]) -> dict[str, Any]:
        threads.append(threading.current_thread())
        return {"handled": name, "args": args}

    monkeypatch.setattr(control_surface_module, "dispatch_command", _dispatch)
    surface = _make_surface(monkeypatch)

    def _schedule_message(_delay: int, _callback: Callable[[], None]) -> None:
        raise AssertionError("schedule_message must not be used to start a command")

    surface.schedule_message = _schedule_message  # type: ignore[method-assign]
    try:
        result = _execute(
            surface, "song_info", {"include_devices": True}, {"request_timeout_ms": 1000}
        )
    finally:
        surface.disconnect()

    assert result == {"handled": "song_info", "args": {"include_devices": True}}
    assert threads == [threading.current_thread()]


def test_surface_keeps_remote_busy_guard(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        control_surface_module,
        "dispatch_command",
        lambda _backend, name, _args: {"name": name},
    )
    surface = _make_surface(monkeypatch)
    surface.MAX_PENDING_COMMANDS = 0

    try:
        with pytest.raises(CommandExecutionError) as exc_info:
            surface._execute_command_from_server_thread(
                "song_info",
                {},
                {"request_timeout_ms": 100},
            )
    finally:
        surface.disconnect()

    assert exc_info.value.code == "REMOTE_BUSY"


def test_surface_times_out_when_live_never_ticks(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        control_surface_module,
        "dispatch_command",
        lambda _backend, name, _args: {"name": name},
    )
    surface = _make_surface(monkeypatch)

    try:
        with pytest.raises(CommandExecutionError) as exc_info:
            surface._execute_command_from_server_thread(
                "song_info",
                {},
                {"request_timeout_ms": 25},
            )
    finally:
        surface.disconnect()

    assert exc_info.value.code == "TIMEOUT"


class _FakeClock:
    """Deterministic stand-in for the ``time`` module used by the drain loop."""

    def __init__(self) -> None:
        self.now = 0.0

    def monotonic(self) -> float:
        return self.now


def _install_drain_harness(
    monkeypatch: pytest.MonkeyPatch,
    *,
    seconds_per_command: float,
) -> tuple[_FakeClock, list[str]]:
    clock = _FakeClock()
    executed: list[str] = []

    def _dispatch(_backend: Any, name: str, _args: dict[str, Any]) -> dict[str, Any]:
        executed.append(name)
        clock.now += seconds_per_command
        return {"name": name}

    monkeypatch.setattr(control_surface_module, "time", clock)
    monkeypatch.setattr(control_surface_module, "dispatch_command", _dispatch)
    return clock, executed


def _enqueue(
    surface: control_surface_module.AbletonCliRemoteSurface, name: str
) -> control_surface_module._CommandRequest:
    request = control_surface_module._CommandRequest(
        name=name,
        args={},
        timeout_ms=1000,
        event=threading.Event(),
    )
    surface._queue.put(request)
    return request


def test_update_display_spreads_a_backlog_over_ticks(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _make_surface(monkeypatch)
    monkeypatch.setattr(control_surface_module, "DRAIN_BUDGET_S", 0.005)
    _clock, executed = _install_drain_harness(monkeypatch, seconds_per_command=0.004)
    names = [f"command-{index}" for index in range(5)]
    requests = [_enqueue(surface, name) for name in names]

    progress = []
    for _ in range(3):
        surface.update_display()
        progress.append(len(executed))

    assert progress == [2, 4, 5]
    assert executed == names
    assert all(request.event.is_set() for request in requests)


def test_exhausted_budget_still_dispatches_one_request(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    surface = _make_surface(monkeypatch)
    monkeypatch.setattr(control_surface_module, "DRAIN_BUDGET_S", 0.0)
    _clock, executed = _install_drain_harness(monkeypatch, seconds_per_command=0.004)
    for index in range(3):
        _enqueue(surface, f"command-{index}")

    surface.update_display()

    assert executed == ["command-0"]


def test_disconnect_fails_the_backlog_instead_of_running_it(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    surface = _make_surface(monkeypatch)
    _clock, executed = _install_drain_harness(monkeypatch, seconds_per_command=0.0)
    requests = [_enqueue(surface, f"command-{index}") for index in range(5)]

    surface.disconnect()

    assert executed == []
    assert surface._queue.empty()
    assert all(request.event.is_set() for request in requests)
    assert {request.error.code for request in requests} == {"REMOTE_BUSY"}  # type: ignore[union-attr]


def test_commands_after_disconnect_fail_without_waiting(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _make_surface(monkeypatch)
    surface.disconnect()

    started = time.monotonic()
    with pytest.raises(CommandExecutionError) as exc_info:
        surface._execute_command_from_server_thread("song_info", {}, {})

    assert exc_info.value.code == "REMOTE_BUSY"
    assert time.monotonic() - started < 1.0


def test_request_racing_disconnect_is_not_left_waiting(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _make_surface(monkeypatch)
    put = surface._queue.put

    def _put_after_disconnect(request: Any) -> None:
        surface.disconnect()
        put(request)

    monkeypatch.setattr(surface._queue, "put", _put_after_disconnect)

    with pytest.raises(CommandExecutionError) as exc_info:
        surface._execute_command_from_server_thread("song_info", {}, {"request_timeout_ms": 2000})

    assert exc_info.value.code == "REMOTE_BUSY"


def test_disconnect_closes_a_multi_tick_command(monkeypatch: pytest.MonkeyPatch) -> None:
    log: list[str] = []

    def _dispatch(_backend: Any, _name: str, _args: dict[str, Any]) -> Any:
        def steps():  # noqa: ANN202
            try:
                yield
                log.append("resumed")
            finally:
                log.append("cleaned up")

        return steps()

    monkeypatch.setattr(control_surface_module, "dispatch_command", _dispatch)
    surface = _make_surface(monkeypatch)
    ticks: list[Callable[[], None]] = []
    surface.schedule_message = lambda _d, callback: ticks.append(callback)  # type: ignore[method-assign]
    request = _enqueue(surface, "locator_add")
    surface.update_display()

    surface.disconnect()
    ticks.pop()()  # a callback Live still delivers after disconnect

    assert log == ["cleaned up"]
    assert request.event.is_set()
    assert request.error.code == "INTERNAL_ERROR"  # type: ignore[union-attr]
    assert request.error.details == {"may_have_executed": True}  # type: ignore[union-attr]


class _TickLaggedSong:
    def __init__(self, *, lag_ticks: int) -> None:
        self.is_playing = False
        self._target = False
        self._ticks_left = 0
        self._lag_ticks = lag_ticks

    def continue_playing(self) -> None:
        self._target = True
        self._ticks_left = self._lag_ticks

    def stop_playing(self) -> None:
        self._target = False
        self._ticks_left = self._lag_ticks

    def tick(self) -> None:
        if self._ticks_left > 0:
            self._ticks_left -= 1
            if self._ticks_left == 0:
                self.is_playing = self._target


def test_transport_play_runs_over_surface_ticks(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _make_surface(monkeypatch)
    song = _TickLaggedSong(lag_ticks=2)
    surface.song = lambda: song  # type: ignore[method-assign]
    scheduled: list[Callable[[], None]] = []
    surface.schedule_message = lambda _d, callback: scheduled.append(callback)  # type: ignore[method-assign]
    request = _enqueue(surface, "transport_play")

    try:
        surface._drain_requests()
        assert not request.event.is_set()
        assert len(scheduled) == 1

        song.tick()
        scheduled.pop()()
        assert not request.event.is_set()
        assert len(scheduled) == 1

        song.tick()
        scheduled.pop()()
        assert request.event.is_set()
        assert request.result == {"is_playing": True}
        assert scheduled == []
    finally:
        surface.disconnect()


def test_failed_server_start_detaches_the_song_listeners(monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[str] = []

    class _EventSourceStub:
        def __init__(self, *_args: Any) -> None:
            pass

        def attach(self) -> tuple[str, ...]:
            calls.append("attach")
            return ()

        def detach(self) -> None:
            calls.append("detach")

    def _start(_self: Any) -> None:
        raise OSError("port in use")

    monkeypatch.setattr(control_surface_module, "LiveEventSource", _EventSourceStub)
    monkeypatch.setattr(_CommandServerStub, "start", _start)

    with pytest.raises(OSError, match="port in use"):
        _make_surface(monkeypatch)

    assert calls == ["attach", "detach"]


@pytest.mark.parametrize(
    "timeout", [float("inf"), float("nan"), 10**30, 24 * 60 * 60 * 1000 + 1, 0, "soon"]
)
def test_unusable_request_timeout_is_rejected_before_queuing(
    monkeypatch: pytest.MonkeyPatch, timeout: object
) -> None:
    surface = _make_surface(monkeypatch)

    with pytest.raises(CommandExecutionError) as exc_info:
        surface._execute_command_from_server_thread(
            "song_info", {}, {"request_timeout_ms": timeout}
        )

    assert exc_info.value.code == "INVALID_ARGUMENT"
    assert surface._queue.empty()


def _enqueue_keyed(
    surface: control_surface_module.AbletonCliRemoteSurface,
    name: str,
    key: str | None,
    args: dict[str, Any] | None = None,
) -> control_surface_module._CommandRequest:
    request = control_surface_module._CommandRequest(
        name=name,
        args=args or {},
        timeout_ms=1000,
        event=threading.Event(),
        idempotency_key=key,
    )
    surface._queue.put(request)
    return request


def _count_dispatches(monkeypatch: pytest.MonkeyPatch, result: dict[str, Any]) -> list[str]:
    dispatched: list[str] = []

    def _dispatch(_backend: Any, name: str, _args: dict[str, Any]) -> dict[str, Any]:
        dispatched.append(name)
        return dict(result)

    monkeypatch.setattr(control_surface_module, "dispatch_command", _dispatch)
    return dispatched


def test_repeating_an_idempotency_key_replays_instead_of_dispatching(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    surface = _make_surface(monkeypatch)
    dispatched = _count_dispatches(monkeypatch, {"tempo": 120.0})

    first = _enqueue_keyed(surface, "song_info", "key-1")
    surface._drain_requests()
    second = _enqueue_keyed(surface, "song_info", "key-1")
    surface._drain_requests()

    assert dispatched == ["song_info"]
    assert first.result == {"tempo": 120.0}
    assert second.result == {"tempo": 120.0, "idempotent_replay": True}


@pytest.mark.parametrize(
    ("name", "args"), [("transport_stop", {"bpm": 120}), ("transport_tempo_set", {"bpm": 90})]
)
def test_idempotency_key_reused_for_another_command_is_rejected(
    monkeypatch: pytest.MonkeyPatch, name: str, args: dict[str, Any]
) -> None:
    surface = _make_surface(monkeypatch)
    dispatched = _count_dispatches(monkeypatch, {"tempo": 120.0})

    _enqueue_keyed(surface, "transport_tempo_set", "key-1", {"bpm": 120})
    reused = _enqueue_keyed(surface, name, "key-1", args)
    retried = _enqueue_keyed(surface, "transport_tempo_set", "key-1", {"bpm": 120})
    surface._drain_requests()

    assert dispatched == ["transport_tempo_set"]
    assert reused.result is None
    assert reused.error.code == "INVALID_ARGUMENT"  # type: ignore[union-attr]
    assert retried.result == {"tempo": 120.0, "idempotent_replay": True}


def test_requests_without_a_key_are_always_dispatched(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    surface = _make_surface(monkeypatch)
    dispatched = _count_dispatches(monkeypatch, {"tempo": 120.0})

    _enqueue_keyed(surface, "song_info", None)
    _enqueue_keyed(surface, "song_info", None)
    surface._drain_requests()

    assert dispatched == ["song_info", "song_info"]


def test_a_failed_command_is_replayed_as_the_same_failure(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from remote_script.AbletonCliRemote.command_backend import CommandError

    surface = _make_surface(monkeypatch)
    dispatched: list[str] = []

    def _dispatch(_backend: Any, name: str, _args: dict[str, Any]) -> dict[str, Any]:
        dispatched.append(name)
        raise CommandError(code="INVALID_ARGUMENT", message="bad track", hint="fix it")

    monkeypatch.setattr(control_surface_module, "dispatch_command", _dispatch)

    _enqueue_keyed(surface, "track_volume_set", "key-1")
    surface._drain_requests()
    second = _enqueue_keyed(surface, "track_volume_set", "key-1")
    surface._drain_requests()

    assert dispatched == ["track_volume_set"]
    assert isinstance(second.error, CommandError)
    assert second.error.code == "INVALID_ARGUMENT"
    assert second.error.message == "bad track"
    assert second.error.details == {"idempotent_replay": True}


def test_cancelled_requests_leave_nothing_to_replay(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _make_surface(monkeypatch)
    dispatched = _count_dispatches(monkeypatch, {"tempo": 120.0})

    cancelled = _enqueue_keyed(surface, "song_info", "key-1")
    cancelled.cancelled = True
    surface._drain_requests()
    assert dispatched == []

    retry = _enqueue_keyed(surface, "song_info", "key-1")
    surface._drain_requests()

    assert dispatched == ["song_info"]
    assert retry.result == {"tempo": 120.0}


def test_response_cache_evicts_the_oldest_keys(monkeypatch: pytest.MonkeyPatch) -> None:
    surface = _make_surface(monkeypatch)
    monkeypatch.setattr(control_surface_module, "IDEMPOTENCY_CACHE_SIZE", 3)
    dispatched = _count_dispatches(monkeypatch, {"tempo": 120.0})

    for index in range(4):
        _enqueue_keyed(surface, "song_info", f"key-{index}")
    surface._drain_requests()
    assert len(dispatched) == 4
    assert list(surface._response_cache) == ["key-1", "key-2", "key-3"]

    # key-0 fell out of the cache, so its retry has to run again.
    evicted_retry = _enqueue_keyed(surface, "song_info", "key-0")
    # key-3 is still cached, so its retry is replayed.
    cached_retry = _enqueue_keyed(surface, "song_info", "key-3")
    surface._drain_requests()

    assert len(dispatched) == 5
    assert evicted_retry.result == {"tempo": 120.0}
    assert cached_retry.result == {"tempo": 120.0, "idempotent_replay": True}


def test_surface_compares_non_ascii_auth_token(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        control_surface_module,
        "dispatch_command",
        lambda _backend, name, args: {"handled": name, "args": args},
    )
    surface = _make_surface(
        monkeypatch,
        remote_config=RemoteConfig(host="127.0.0.1", port=8765, auth_token="비밀-토큰"),
    )

    try:
        result = _execute(
            surface,
            "song_info",
            {},
            {"request_timeout_ms": 100, "auth_token": "비밀-토큰"},
        )
        with pytest.raises(CommandExecutionError) as wrong_token:
            surface._execute_command_from_server_thread(
                "song_info",
                {},
                {"request_timeout_ms": 100, "auth_token": "다른-토큰"},
            )
    finally:
        surface.disconnect()

    assert result == {"handled": "song_info", "args": {}}
    assert wrong_token.value.code == "UNAUTHORIZED"
