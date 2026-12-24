from __future__ import annotations

import hashlib
import hmac
import inspect
import json
import queue
import threading
import time
from collections import OrderedDict
from collections.abc import Callable, Generator
from dataclasses import dataclass, field
from typing import Any

from .command_backend import CommandError, RemoteErrorCode, dispatch_command
from .events import EVENT_NAMES, EventBroker, Subscription, UnknownEventError
from .live_backend import LiveBackend
from .live_events import LiveEventSource
from .remote_config import load_remote_config
from .server import AbletonCommandServer, CommandExecutionError

try:
    from _Framework.ControlSurface import ControlSurface as _ControlSurface  # type: ignore
except Exception:  # pragma: no cover - only used outside Ableton for local checks

    class _ControlSurface:  # type: ignore[too-many-ancestors]
        def __init__(self, *_args, **_kwargs) -> None:
            pass

        def disconnect(self) -> None:
            pass

        def update_display(self) -> None:
            pass

        def schedule_message(self, _delay: int, callback: Callable[[], None]) -> None:
            callback()


#: Time a single drain tick may spend on Live's main thread before yielding.
#:
#: ``_drain_requests`` runs from ``update_display`` on the same thread that
#: renders Live's UI and services audio, and ``MAX_PENDING_COMMANDS`` lets 512
#: requests queue up — an unbounded drain would run all 512 Live API operations
#: inside one tick and freeze the UI or drop audio. 5 ms is about a third of a
#: 60 Hz frame: long enough that an ordinary burst clears in one or two ticks,
#: short enough to stay imperceptible. Requests past the budget are not
#: dropped; the next ``update_display`` tick picks them up.
DRAIN_BUDGET_S = 0.005


#: How many completed responses are kept for idempotency-key replay.
#: A retry follows within one request timeout, so only recent keys can ever be
#: hit; 256 covers a deep `batch stream` burst while keeping the cache small
#: enough to be irrelevant to Live's memory. Eviction is FIFO by insertion.
IDEMPOTENCY_CACHE_SIZE = 256

#: Reserved result/details field marking a response that was replayed from the
#: idempotency cache instead of being executed again. No command handler may
#: return a result key by this name.
IDEMPOTENT_REPLAY_FIELD = "idempotent_replay"


#: Longest accepted request_timeout_ms (24 h). ``Event.wait`` raises
#: OverflowError past a platform limit, about 49 days on Windows.
MAX_REQUEST_TIMEOUT_MS = 24 * 60 * 60 * 1000


@dataclass(slots=True)
class _CommandRequest:
    name: str
    args: dict[str, Any]
    timeout_ms: int
    event: threading.Event
    idempotency_key: str | None = None
    result: dict[str, Any] | None = None
    error: Exception | None = None
    lock: threading.Lock = field(default_factory=threading.Lock)
    cancelled: bool = False
    executing: bool = False
    fingerprint: str | None = None

    def __post_init__(self) -> None:
        # Hashed here, on the socket thread, so large args do not stall Live's main thread.
        if self.idempotency_key is not None:
            payload = json.dumps([self.name, self.args], sort_keys=True)
            self.fingerprint = hashlib.sha256(payload.encode("utf-8")).hexdigest()


@dataclass(slots=True)
class _CachedResponse:
    """A completed dispatch, kept so a retry can replay it instead of rerunning."""

    fingerprint: str | None = None
    result: dict[str, Any] | None = None
    error: CommandError | None = None


def _shutting_down_error() -> CommandError:
    # REMOTE_BUSY tells clients the command never ran, so a retry is safe.
    return CommandError(
        code=RemoteErrorCode.REMOTE_BUSY.value,
        message="Remote Script is shutting down",
        hint="Retry once Ableton Live has reloaded the Remote Script.",
    )


def _as_command_error(error: Exception) -> CommandError:
    """Normalize a dispatch failure for caching.

    Mirrors how ``_execute_command_from_server_thread`` renders a
    non-``CommandError`` exception, so a replayed failure is byte-identical to
    the original apart from the replay marker.
    """
    if isinstance(error, CommandError):
        return error
    return CommandError(
        code=RemoteErrorCode.INTERNAL_ERROR.value,
        message=str(error),
        hint="Check Ableton Log.txt for details.",
    )


def _mark_request_timed_out(request: _CommandRequest) -> bool:
    """Cancel a request whose client-side wait timed out.

    Returns ``may_have_executed``: True only when the drain loop had already
    committed to dispatching the request (``executing`` was set) before the
    cancellation was observed, meaning it cannot be stopped.
    """
    with request.lock:
        request.cancelled = True
        return request.executing


class AbletonCliRemoteSurface(_ControlSurface):
    """Ableton Control Surface that exposes a local command server."""

    DEFAULT_COMMAND_WAIT_TIMEOUT_MS = 15000
    MAX_PENDING_COMMANDS = 512

    def __init__(self, c_instance):  # noqa: ANN001
        super().__init__(c_instance)
        self._backend = LiveBackend(self)
        self._queue: queue.Queue[_CommandRequest] = queue.Queue()
        self._disconnected = False
        # The multi-tick command in progress, if any; it holds the queue until it ends.
        self._deferred: tuple[_CommandRequest, Generator[None, None, dict[str, Any]]] | None = None
        # Read and written only from `_drain_requests`, i.e. only on Live's
        # main thread, which serializes dispatch — so no lock is needed and no
        # request can observe another one mid-flight under the same key.
        self._response_cache: OrderedDict[str, _CachedResponse] = OrderedDict()
        remote_config = load_remote_config()
        self._auth_token = remote_config.auth_token
        self._event_broker = EventBroker()
        # Listeners are registered here, on Live's main thread, once —
        # never from a socket thread when a client subscribes.
        self._event_source = LiveEventSource(lambda: self.song(), self._event_broker)
        self._available_events = self._event_source.attach()
        self._command_server = AbletonCommandServer(
            host=remote_config.host,
            port=remote_config.port,
            command_executor=self._execute_command_from_server_thread,
            event_subscriber=self._subscribe_from_server_thread,
            event_unsubscriber=self._event_broker.unsubscribe,
        )
        try:
            self._command_server.start()
        except Exception:
            # Live drops this half-built surface, so nothing else would remove the listeners.
            self._event_source.detach()
            raise

    @property
    def available_events(self) -> tuple[str, ...]:
        return self._available_events

    def _require_auth(self, meta: dict[str, Any]) -> None:
        provided_auth_token = meta.get("auth_token")
        if self._auth_token is not None and (
            not isinstance(provided_auth_token, str)
            # compare_digest rejects non-ASCII str, so compare UTF-8 bytes.
            or not hmac.compare_digest(
                provided_auth_token.encode("utf-8"), self._auth_token.encode("utf-8")
            )
        ):
            raise CommandExecutionError(
                code=RemoteErrorCode.UNAUTHORIZED.value,
                message="Missing or invalid auth token",
                hint=(
                    "Set the same auth_token in the CLI config and in "
                    "AbletonCliRemote/remote_config.json."
                ),
            )

    def _subscribe_from_server_thread(
        self, args: dict[str, Any], meta: dict[str, Any]
    ) -> Subscription:
        self._require_auth(meta)
        requested = args.get("events", list(self._available_events))
        if not isinstance(requested, list) or not all(isinstance(item, str) for item in requested):
            raise CommandExecutionError(
                code=RemoteErrorCode.INVALID_ARGUMENT.value,
                message="events must be a list of event names",
                hint=f"Use any of: {', '.join(self._available_events) or '(none available)'}.",
            )
        names = requested or list(self._available_events)
        unavailable = [name for name in names if name not in self._available_events]
        if unavailable:
            raise CommandExecutionError(
                code=RemoteErrorCode.INVALID_ARGUMENT.value,
                message=f"events not available in this Live version: {sorted(unavailable)}",
                hint=f"Use any of: {', '.join(self._available_events) or '(none available)'}.",
                details={
                    "available_events": list(self._available_events),
                    "known_events": list(EVENT_NAMES),
                },
            )
        try:
            return self._event_broker.subscribe(names)
        except UnknownEventError as exc:
            raise CommandExecutionError(
                code=RemoteErrorCode.INVALID_ARGUMENT.value,
                message=str(exc),
                hint=f"Use any of: {', '.join(EVENT_NAMES)}.",
            ) from exc

    def _parse_request_timeout_ms(self, meta: dict[str, Any]) -> int:
        raw_timeout = meta.get("request_timeout_ms", self.DEFAULT_COMMAND_WAIT_TIMEOUT_MS)
        try:
            timeout_ms = int(raw_timeout)
        except (TypeError, ValueError, OverflowError) as exc:
            raise CommandExecutionError(
                code="INVALID_ARGUMENT",
                message=f"request_timeout_ms must be an integer, got {raw_timeout!r}",
                hint="Provide a positive integer request_timeout_ms in request meta.",
            ) from exc
        if timeout_ms <= 0:
            raise CommandExecutionError(
                code="INVALID_ARGUMENT",
                message=f"request_timeout_ms must be positive, got {timeout_ms}",
                hint="Provide request_timeout_ms > 0 in request meta.",
            )
        if timeout_ms > MAX_REQUEST_TIMEOUT_MS:
            raise CommandExecutionError(
                code="INVALID_ARGUMENT",
                message=f"request_timeout_ms must be at most {MAX_REQUEST_TIMEOUT_MS}",
                hint="Lower request_timeout_ms in request meta.",
            )
        return timeout_ms

    def _execute_command_from_server_thread(
        self, name: str, args: dict[str, Any], meta: dict[str, Any]
    ) -> dict[str, Any]:
        self._require_auth(meta)
        if self._disconnected:
            error = _shutting_down_error()
            raise CommandExecutionError(code=error.code, message=error.message, hint=error.hint)
        if self._queue.qsize() >= self.MAX_PENDING_COMMANDS:
            raise CommandExecutionError(
                code="REMOTE_BUSY",
                message="Remote command queue is full",
                hint="Reduce command throughput or retry after Live becomes responsive.",
                details={"max_pending_commands": self.MAX_PENDING_COMMANDS},
            )
        timeout_ms = self._parse_request_timeout_ms(meta)
        request = _CommandRequest(
            name=name,
            args=args,
            timeout_ms=timeout_ms,
            event=threading.Event(),
            idempotency_key=meta.get("idempotency_key"),
        )
        self._queue.put(request)
        if self._disconnected:
            # Checked after the put, so a request racing disconnect() is never left waiting.
            self._fail_pending_requests()
        if not request.event.wait(timeout=timeout_ms / 1000):
            may_have_executed = _mark_request_timed_out(request)
            raise CommandExecutionError(
                code="TIMEOUT",
                message="Timed out waiting for Ableton main thread",
                hint="Retry the command while Ableton Live is responsive.",
                details={
                    "request_timeout_ms": timeout_ms,
                    "may_have_executed": may_have_executed,
                },
            )

        if request.error is not None:
            if isinstance(request.error, CommandError):
                raise CommandExecutionError(
                    code=request.error.code,
                    message=request.error.message,
                    hint=request.error.hint,
                    details=request.error.details,
                ) from request.error
            raise CommandExecutionError(
                code="INTERNAL_ERROR",
                message=str(request.error),
                hint="Check Ableton Log.txt for details.",
            ) from request.error

        return request.result or {}

    def _remember_response(self, request: _CommandRequest) -> None:
        key = request.idempotency_key
        if key is None:
            return
        if request.error is not None:
            entry = _CachedResponse(request.fingerprint, error=_as_command_error(request.error))
        else:
            entry = _CachedResponse(request.fingerprint, result=request.result)
        self._response_cache.pop(key, None)
        self._response_cache[key] = entry
        while len(self._response_cache) > IDEMPOTENCY_CACHE_SIZE:
            self._response_cache.popitem(last=False)

    def _replay_cached_response(self, request: _CommandRequest) -> bool:
        """Answer from the cache when this key already ran. Returns True on a hit.

        A key reused for a different command is answered with an error, never
        with the other command's response.
        """
        key = request.idempotency_key
        if key is None:
            return False
        entry = self._response_cache.get(key)
        if entry is None:
            return False
        if entry.fingerprint != request.fingerprint:
            request.error = CommandError(
                code=RemoteErrorCode.INVALID_ARGUMENT.value,
                message="idempotency_key was already used for a different command or args",
                hint="Use a new idempotency_key for each distinct command.",
            )
        elif entry.error is not None:
            request.error = CommandError(
                code=entry.error.code,
                message=entry.error.message,
                hint=entry.error.hint,
                details={**(entry.error.details or {}), IDEMPOTENT_REPLAY_FIELD: True},
            )
        else:
            request.result = {**(entry.result or {}), IDEMPOTENT_REPLAY_FIELD: True}
        return True

    def _drain_requests(self, budget_s: float | None = None) -> None:
        """Execute queued requests; ``budget_s=None`` drains without a deadline.

        The budget is only checked *between* requests. A dispatch that has
        already started always runs to completion — abandoning it midway would
        leave Live in a half-applied state — and at least one request is always
        processed, so an unusually small budget cannot starve the queue.
        """
        if self._deferred is not None:
            return
        deadline = None if budget_s is None else time.monotonic() + budget_s
        dispatched = 0
        while True:
            if deadline is not None and dispatched and time.monotonic() >= deadline:
                return
            try:
                request = self._queue.get_nowait()
            except queue.Empty:
                return

            with request.lock:
                if request.cancelled:
                    # Never dispatched, so there is nothing to remember: a retry
                    # of this key must actually run the command.
                    request.event.set()
                    continue
                request.executing = True

            if self._replay_cached_response(request):
                request.event.set()
                continue

            dispatched += 1
            try:
                result = dispatch_command(self._backend, request.name, request.args)
            except Exception as exc:  # noqa: BLE001
                request.error = exc
                self._finish_request(request)
                continue
            if inspect.isgenerator(result):
                # A multi-tick command (e.g. locators): resume it on later ticks and hold
                # the queue meanwhile so no other command runs between its steps.
                self._deferred = (request, result)
                self._advance_deferred(request, result)
                return
            request.result = result
            self._finish_request(request)

    def _finish_request(self, request: _CommandRequest) -> None:
        # Recorded even when the client already gave up waiting — that
        # abandoned response is exactly what a retry needs to replay
        # instead of applying the command a second time.
        self._remember_response(request)
        request.event.set()

    def _advance_deferred(
        self, request: _CommandRequest, steps: Generator[None, None, dict[str, Any]]
    ) -> None:
        if self._disconnected:
            return
        try:
            next(steps)
        except StopIteration as stop:
            request.result = stop.value
        except Exception as exc:  # noqa: BLE001
            request.error = exc
        else:
            self.schedule_message(1, lambda: self._advance_deferred(request, steps))
            return
        self._deferred = None
        self._finish_request(request)

    def _fail_pending_requests(self) -> None:
        while True:
            try:
                request = self._queue.get_nowait()
            except queue.Empty:
                return
            request.error = _shutting_down_error()
            request.event.set()

    def _abort_deferred(self) -> None:
        if self._deferred is None:
            return
        request, steps = self._deferred
        self._deferred = None
        try:
            # Runs the generator's cleanup, e.g. restoring the playhead.
            steps.close()
        except Exception:  # noqa: BLE001 - Live may already be tearing down
            pass
        request.error = CommandError(
            code=RemoteErrorCode.INTERNAL_ERROR.value,
            message=f"{request.name} was interrupted: Remote Script is shutting down",
            hint="Check the set in Live before retrying; the command may be partly applied.",
            details={"may_have_executed": True},
        )
        request.event.set()

    def update_display(self) -> None:
        super().update_display()
        # The only place queued commands run: Live calls this on its main thread every tick.
        self._drain_requests(budget_s=DRAIN_BUDGET_S)

    def disconnect(self) -> None:
        self._disconnected = True
        # Stopped first, so handlers close their connections once the errors below are sent.
        self._command_server.stop()
        # Queued commands must not change the set while Live tears it down.
        self._abort_deferred()
        self._fail_pending_requests()
        self._event_source.detach()
        self._event_broker.close()
        super().disconnect()
