from __future__ import annotations

import json
import socket
import threading
import time
from collections.abc import Callable
from typing import Any

import pytest

import remote_script.AbletonCliRemote.server as server_module
from remote_script.AbletonCliRemote.command_backend import PROTOCOL_VERSION
from remote_script.AbletonCliRemote.events import EventBroker
from remote_script.AbletonCliRemote.server import (
    AbletonCommandServer,
    CommandExecutionError,
    _parse_command_request,
)


def test_parse_command_request_accepts_strict_protocol_shape() -> None:
    request = _parse_command_request(
        {
            "type": "command",
            "name": "song_info",
            "args": {},
            "meta": {"request_timeout_ms": 15000},
            "request_id": "request-1",
            "protocol_version": 3,
        }
    )

    assert request == ("request-1", "command", "song_info", {}, {"request_timeout_ms": 15000})


@pytest.mark.parametrize(
    "payload",
    [
        [],
        {
            "type": "command",
            "name": "song_info",
            "args": {},
            "meta": {},
            "request_id": "request-1",
            "protocol_version": 3,
            "extra": "not allowed",
        },
        {
            "type": "command",
            "name": "",
            "args": {},
            "meta": {},
            "request_id": "request-1",
            "protocol_version": 3,
        },
        {
            "type": "command",
            "name": "song_info",
            "args": [],
            "meta": {},
            "request_id": "request-1",
            "protocol_version": 3,
        },
        {
            "type": "command",
            "name": "song_info",
            "args": {},
            "meta": {},
            "request_id": "request-1",
            "protocol_version": True,
        },
    ],
)
def test_parse_command_request_rejects_invalid_protocol_shape(payload: object) -> None:
    with pytest.raises(CommandExecutionError) as exc_info:
        _parse_command_request(payload)

    assert exc_info.value.code == "INVALID_ARGUMENT"


def _start_server(
    executor: Callable[[str, dict[str, Any], dict[str, Any]], dict[str, Any]],
) -> tuple[AbletonCommandServer, int]:
    server = AbletonCommandServer(host="127.0.0.1", port=0, command_executor=executor)
    server.start()
    port = server._server.server_address[1]  # noqa: SLF001
    return server, port


def test_handle_returns_invalid_argument_for_malformed_json() -> None:
    def _executor(name: str, args: dict[str, Any], meta: dict[str, Any]) -> dict[str, Any]:
        raise AssertionError("command_executor must not run for malformed JSON")

    server, port = _start_server(_executor)
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
            sock.sendall(b"not json\n")
            with sock.makefile("rb") as file_obj:
                raw = file_obj.readline()
    finally:
        server.stop()

    response = json.loads(raw.decode("utf-8"))

    assert response["ok"] is False
    assert response["error"]["code"] == "INVALID_ARGUMENT"


def _request_line(request_id: str, name: str = "ping") -> bytes:
    payload = {
        "type": "command",
        "name": name,
        "args": {},
        "meta": {},
        "request_id": request_id,
        "protocol_version": PROTOCOL_VERSION,
    }
    return (json.dumps(payload) + "\n").encode("utf-8")


def test_handle_processes_multiple_requests_on_one_connection() -> None:
    calls: list[str] = []

    def _executor(name: str, args: dict[str, Any], meta: dict[str, Any]) -> dict[str, Any]:
        calls.append(name)
        return {"pong": name}

    server, port = _start_server(_executor)
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
            with sock.makefile("rwb") as file_obj:
                file_obj.write(_request_line("request-1", "ping"))
                file_obj.flush()
                first = json.loads(file_obj.readline().decode("utf-8"))

                file_obj.write(_request_line("request-2", "ping"))
                file_obj.flush()
                second = json.loads(file_obj.readline().decode("utf-8"))
    finally:
        server.stop()

    assert calls == ["ping", "ping"]
    assert first["ok"] is True
    assert first["request_id"] == "request-1"
    assert second["ok"] is True
    assert second["request_id"] == "request-2"


def test_handle_closes_connection_after_malformed_json_line() -> None:
    def _executor(name: str, args: dict[str, Any], meta: dict[str, Any]) -> dict[str, Any]:
        raise AssertionError("command_executor must not run for malformed JSON")

    server, port = _start_server(_executor)
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
            with sock.makefile("rwb") as file_obj:
                file_obj.write(b"not json\n")
                file_obj.flush()
                first = json.loads(file_obj.readline().decode("utf-8"))

                # After the server closes the connection, reading yields a
                # clean EOF on POSIX but may raise ConnectionAbortedError or
                # ConnectionResetError on Windows once the follow-up write
                # has triggered an RST. Both signal the same server behavior.
                try:
                    file_obj.write(_request_line("request-2", "ping"))
                    file_obj.flush()
                    trailing = file_obj.readline()
                except ConnectionError:
                    trailing = b""
    finally:
        server.stop()

    assert first["error"]["code"] == "INVALID_ARGUMENT"
    assert trailing == b""


def _command_payload(meta: dict[str, object]) -> dict[str, object]:
    return {
        "type": "command",
        "name": "song_info",
        "args": {},
        "meta": meta,
        "request_id": "request-1",
        "protocol_version": 3,
    }


def test_parse_command_request_accepts_an_idempotency_key() -> None:
    request = _parse_command_request(_command_payload({"idempotency_key": "step-key"}))

    assert request[4] == {"idempotency_key": "step-key"}


@pytest.mark.parametrize("key", ["", 42, None, "x" * 129])
def test_parse_command_request_rejects_an_invalid_idempotency_key(key: object) -> None:
    with pytest.raises(CommandExecutionError) as exc_info:
        _parse_command_request(_command_payload({"idempotency_key": key}))

    assert exc_info.value.code == "INVALID_ARGUMENT"


def test_oversized_request_line_is_rejected_and_the_connection_closed(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def _executor(name: str, args: dict[str, Any], meta: dict[str, Any]) -> dict[str, Any]:
        raise AssertionError("command_executor must not run for an oversized line")

    monkeypatch.setattr(server_module, "MAX_LINE_BYTES", 1024)
    server, port = _start_server(_executor)
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
            sock.sendall(b"x" * 1500 + b"\n")
            with sock.makefile("rb") as file_obj:
                response = json.loads(file_obj.readline())
                trailing = file_obj.readline()
    finally:
        server.stop()

    assert response["error"]["code"] == "INVALID_ARGUMENT"
    assert "1024" in response["error"]["message"]
    assert trailing == b""


@pytest.mark.parametrize("value", [float("nan"), object()])
def test_unserializable_result_becomes_a_valid_internal_error_line(value: object) -> None:
    server, port = _start_server(lambda _name, _args, _meta: {"value": value})
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
            sock.sendall(_request_line("request-1"))
            with sock.makefile("rb") as file_obj:
                response = json.loads(file_obj.readline())
    finally:
        server.stop()

    assert response["ok"] is False
    assert response["request_id"] == "request-1"
    assert response["error"]["code"] == "INTERNAL_ERROR"


def test_connection_closes_after_the_response_once_the_server_is_stopping() -> None:
    entered, release = threading.Event(), threading.Event()

    def _executor(name: str, args: dict[str, Any], meta: dict[str, Any]) -> dict[str, Any]:
        entered.set()
        release.wait(timeout=2)
        return {}

    server, port = _start_server(_executor)
    with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
        sock.sendall(_request_line("request-1"))
        assert entered.wait(timeout=2)
        server.stop()
        release.set()
        with sock.makefile("rb") as file_obj:
            assert json.loads(file_obj.readline())["ok"] is True
            assert file_obj.readline() == b""


@pytest.mark.parametrize("trailing", [b"", b"ignored bytes"])
def test_idle_event_stream_ends_when_the_client_disconnects(trailing: bytes) -> None:
    broker = EventBroker()
    server = AbletonCommandServer(
        host="127.0.0.1",
        port=0,
        command_executor=lambda _name, _args, _meta: {},
        event_subscriber=lambda _args, _meta: broker.subscribe(["tempo"]),
        event_unsubscriber=broker.unsubscribe,
    )
    server.start()
    port = server._server.server_address[1]  # noqa: SLF001
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2.0) as sock:
            line = _request_line("request-1").replace(b'"command"', b'"subscribe"')
            sock.sendall(line)
            with sock.makefile("rb") as file_obj:
                assert json.loads(file_obj.readline())["ok"] is True
            sock.sendall(trailing)
            time.sleep(server_module._EVENT_POLL_INTERVAL_S * 1.5)  # noqa: SLF001
            assert broker.subscription_count == 1

        deadline = time.monotonic() + 3
        while broker.subscription_count and time.monotonic() < deadline:
            time.sleep(0.02)
        assert broker.subscription_count == 0
    finally:
        server.stop()
