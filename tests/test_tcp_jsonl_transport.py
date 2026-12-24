from __future__ import annotations

import json
import socket
import threading
from collections.abc import Iterator

import pytest

from ableton_cli.client.backends import _TransportBackend
from ableton_cli.client.transport import ReplayTransport, TcpJsonlTransport, socket_timeout_ms
from ableton_cli.config import Settings
from ableton_cli.errors import AppError


class _FakeJsonlServer:
    """A minimal threaded TCP JSONL echo server used to observe connection reuse."""

    def __init__(self) -> None:
        self._socket = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self._socket.bind(("127.0.0.1", 0))
        self._socket.listen(1)
        self.port = self._socket.getsockname()[1]
        self.accept_count = 0
        self._connections: list[socket.socket] = []
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self) -> None:
        self._socket.settimeout(0.1)
        while not self._stop.is_set():
            try:
                conn, _addr = self._socket.accept()
            except TimeoutError:
                continue
            self.accept_count += 1
            self._connections.append(conn)
            threading.Thread(target=self._handle_connection, args=(conn,), daemon=True).start()

    def _handle_connection(self, conn: socket.socket) -> None:
        with conn, conn.makefile("rwb") as file_obj:
            while True:
                raw = file_obj.readline()
                if not raw:
                    return
                request = json.loads(raw.decode("utf-8"))
                response = {
                    "ok": True,
                    "request_id": request.get("request_id"),
                    "protocol_version": request.get("protocol_version"),
                    "result": {"echo": request.get("name")},
                    "error": None,
                }
                file_obj.write((json.dumps(response) + "\n").encode("utf-8"))
                file_obj.flush()

    def stop(self) -> None:
        self._stop.set()
        self._thread.join(timeout=1.0)
        for conn in self._connections:
            try:
                conn.close()
            except OSError:
                pass
        self._socket.close()


@pytest.fixture
def fake_server() -> Iterator[_FakeJsonlServer]:
    server = _FakeJsonlServer()
    try:
        yield server
    finally:
        server.stop()


def _request(request_id: str, name: str = "ping") -> dict[str, object]:
    return {
        "type": "command",
        "name": name,
        "args": {},
        "meta": {},
        "request_id": request_id,
        "protocol_version": 2,
    }


def test_send_reuses_a_single_connection_across_calls(fake_server: _FakeJsonlServer) -> None:
    transport = TcpJsonlTransport(host="127.0.0.1", port=fake_server.port, timeout_ms=2000)
    try:
        first = transport.send(_request("request-1"))
        second = transport.send(_request("request-2"))
    finally:
        transport.close()

    assert first["result"] == {"echo": "ping"}
    assert second["result"] == {"echo": "ping"}
    assert fake_server.accept_count == 1


def test_socket_read_deadline_outlives_the_request_deadline() -> None:
    transport = TcpJsonlTransport(host="127.0.0.1", port=1, timeout_ms=5000)

    assert transport.request_timeout_s == 5.0
    assert transport.socket_timeout_s > transport.request_timeout_s


def test_socket_timeout_is_derived_in_one_place() -> None:
    transport = TcpJsonlTransport(host="127.0.0.1", port=1, timeout_ms=5000)

    assert transport.socket_timeout_s == socket_timeout_ms(5000) / 1000


def test_established_socket_uses_the_grace_extended_deadline(
    fake_server: _FakeJsonlServer,
) -> None:
    transport = TcpJsonlTransport(host="127.0.0.1", port=fake_server.port, timeout_ms=2000)
    try:
        transport.send(_request("request-1"))
        assert transport._sock is not None
        assert transport._sock.gettimeout() == transport.socket_timeout_s
    finally:
        transport.close()


def test_close_then_send_opens_a_new_connection(fake_server: _FakeJsonlServer) -> None:
    transport = TcpJsonlTransport(host="127.0.0.1", port=fake_server.port, timeout_ms=2000)
    try:
        transport.send(_request("request-1"))
        transport.close()
        transport.send(_request("request-2"))
    finally:
        transport.close()

    assert fake_server.accept_count == 2


def test_interrupt_during_read_closes_the_connection() -> None:
    transport = TcpJsonlTransport(host="127.0.0.1", port=1, timeout_ms=2000)
    closed: list[str] = []

    class _InterruptingFile:
        def write(self, _data: bytes) -> None:
            return None

        def flush(self) -> None:
            return None

        def readline(self) -> bytes:
            raise KeyboardInterrupt

        def close(self) -> None:
            closed.append("file")

    class _Socket:
        def close(self) -> None:
            closed.append("socket")

    transport._file = _InterruptingFile()
    transport._sock = _Socket()  # type: ignore[assignment]

    with pytest.raises(KeyboardInterrupt):
        transport.send(_request("request-1"))

    assert closed == ["file", "socket"]
    assert transport._file is None
    assert transport._sock is None


@pytest.mark.parametrize(
    ("line", "code"),
    [(b"nope\n", "PROTOCOL_MALFORMED_JSON"), (b"[1]\n", "PROTOCOL_INVALID_RESPONSE")],
)
def test_an_undecodable_response_drops_the_connection(line: bytes, code: str) -> None:
    ours, theirs = socket.socketpair()
    transport = TcpJsonlTransport(host="127.0.0.1", port=1, timeout_ms=1000)
    transport._sock, transport._file = ours, ours.makefile("rwb")  # noqa: SLF001
    with theirs:
        theirs.sendall(line)
        with pytest.raises(AppError) as exc_info:
            transport.send({"name": "ping"})

    assert exc_info.value.error_code == code
    assert transport._sock is None and transport._file is None  # noqa: SLF001


def test_a_mismatched_response_drops_the_connection() -> None:
    class _Transport:
        closed = False

        def send(self, payload: dict) -> dict:
            return {
                "ok": True,
                "request_id": "another-request",
                "protocol_version": payload["protocol_version"],
                "result": {},
                "error": None,
            }

        def close(self) -> None:
            self.closed = True

    transport = _Transport()
    with pytest.raises(AppError):
        _TransportBackend(Settings(), transport).dispatch("ping", {})

    assert transport.closed


def test_a_non_utf8_replay_file_is_an_invalid_argument(tmp_path) -> None:  # noqa: ANN001
    path = tmp_path / "replay.jsonl"
    path.write_bytes(b"\xe9\n")

    with pytest.raises(AppError) as exc_info:
        ReplayTransport(path=str(path))

    assert exc_info.value.error_code == "INVALID_ARGUMENT"
