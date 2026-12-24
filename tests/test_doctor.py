from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

from ableton_cli import __version__
from ableton_cli.capabilities import compute_command_set_hash, required_remote_commands
from ableton_cli.config import Settings
from ableton_cli.doctor import run_doctor
from ableton_cli.errors import AppError, ExitCode
from ableton_cli.plugins.status import PluginHealth


class _PlatformPathsStub:
    def __init__(self, candidates: list[str] | None = None) -> None:
        self._candidates = [Path(path) for path in (candidates or [])]

    def remote_script_candidate_dirs(self) -> list[Path]:
        return self._candidates

    def claude_home_dir(self) -> Path:
        return Path("/unused")

    def cursor_home_dir(self) -> Path:
        return Path("/unused")


class _ClientStub:
    def __init__(self, ping_payload: dict[str, object] | None = None) -> None:
        self._ping_payload = ping_payload

    def ping(self):  # noqa: ANN201
        if self._ping_payload is not None:
            return self._ping_payload
        raise AppError(
            error_code="ABLETON_NOT_REACHABLE",
            message="not reachable",
            hint="start ableton",
            exit_code=ExitCode.ABLETON_NOT_CONNECTED,
        )


def test_doctor_handles_unreachable_remote(monkeypatch) -> None:
    monkeypatch.setattr("ableton_cli.doctor.AbletonClient", lambda settings: _ClientStub())
    monkeypatch.setattr("ableton_cli.doctor.read_live_dialog", lambda: None)

    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=2000,
            log_level="INFO",
            log_file=None,
            protocol_version=2,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )

    assert "summary" in result
    assert "checks" in result
    checks = {item["name"]: item for item in result["checks"]}
    assert checks["remote_ping"]["status"] == "FAIL"
    assert "start ableton" in checks["remote_ping"]["hint"].lower()
    assert checks["timeout_ms"]["status"] == "WARN"
    assert checks["remote_script_version"]["status"] == "WARN"


def test_doctor_fails_when_ping_has_no_supported_commands(monkeypatch) -> None:
    ping_payload = {
        "protocol_version": 2,
        "remote_script_version": "0.2.0",
    }
    monkeypatch.setattr(
        "ableton_cli.doctor.AbletonClient",
        lambda settings: _ClientStub(ping_payload=ping_payload),
    )

    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=2000,
            log_level="INFO",
            log_file=None,
            protocol_version=2,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )

    checks = {item["name"]: item for item in result["checks"]}
    assert checks["remote_ping"]["status"] == "PASS"
    assert checks["remote_capabilities"]["status"] == "FAIL"
    assert checks["remote_capabilities"]["details"]["supported_commands"] == []


def test_doctor_fails_when_remote_is_missing_required_commands(monkeypatch) -> None:
    supported_commands = ["ping", "transport_play"]
    ping_payload = {
        "protocol_version": 2,
        "remote_script_version": "0.2.0",
        "supported_commands": supported_commands,
        "command_set_hash": compute_command_set_hash(supported_commands),
    }
    monkeypatch.setattr(
        "ableton_cli.doctor.AbletonClient",
        lambda settings: _ClientStub(ping_payload=ping_payload),
    )

    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=2000,
            log_level="INFO",
            log_file=None,
            protocol_version=2,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )

    checks = {item["name"]: item for item in result["checks"]}
    assert checks["remote_capabilities"]["status"] == "FAIL"
    missing = checks["remote_capabilities"]["details"]["missing_commands"]
    assert "get_clip_notes" in missing
    assert len(missing) == len(required_remote_commands()) - len(supported_commands)


def test_doctor_protocol_mismatch_hint_mentions_protocol_setter(monkeypatch) -> None:
    supported_commands = sorted(required_remote_commands())
    ping_payload = {
        "protocol_version": 99,
        "remote_script_version": "0.2.0",
        "supported_commands": supported_commands,
        "command_set_hash": compute_command_set_hash(supported_commands),
    }
    monkeypatch.setattr(
        "ableton_cli.doctor.AbletonClient",
        lambda settings: _ClientStub(ping_payload=ping_payload),
    )

    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=15000,
            log_level="INFO",
            log_file=None,
            protocol_version=2,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )
    checks = {item["name"]: item for item in result["checks"]}
    assert checks["protocol_version"]["status"] == "FAIL"
    assert "config set protocol_version" in (checks["protocol_version"]["hint"] or "")


def _ping_payload(remote_script_version: str) -> dict[str, object]:
    supported_commands = sorted(required_remote_commands())
    return {
        "protocol_version": 3,
        "remote_script_version": remote_script_version,
        "supported_commands": supported_commands,
        "command_set_hash": compute_command_set_hash(supported_commands),
    }


def _run_doctor_with_ping(monkeypatch, ping_payload: dict[str, object]) -> dict[str, dict]:
    monkeypatch.setattr(
        "ableton_cli.doctor.AbletonClient",
        lambda settings: _ClientStub(ping_payload=ping_payload),
    )
    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=15000,
            log_level="INFO",
            log_file=None,
            protocol_version=3,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )
    return {item["name"]: item for item in result["checks"]}


def test_doctor_fails_when_running_remote_script_version_differs(monkeypatch) -> None:
    checks = _run_doctor_with_ping(monkeypatch, _ping_payload("0.4.0"))

    check = checks["remote_script_version"]
    assert check["status"] == "FAIL"
    assert "install-remote-script --yes" in (check["hint"] or "")
    assert check["details"] == {
        "cli_version": __version__,
        "remote_script_version": "0.4.0",
    }


def test_doctor_passes_when_running_remote_script_matches_cli(monkeypatch) -> None:
    checks = _run_doctor_with_ping(monkeypatch, _ping_payload(__version__))

    assert checks["remote_script_version"]["status"] == "PASS"


def _install_fake_remote_script(
    tmp_path: Path, *, init_source: str = "x = 1\n"
) -> tuple[Path, Path]:
    source = tmp_path / "source" / "AbletonCliRemote"
    source.mkdir(parents=True)
    (source / "__init__.py").write_text(init_source, encoding="utf-8")
    installed_root = tmp_path / "Remote Scripts"
    installed = installed_root / "AbletonCliRemote"
    installed.mkdir(parents=True)
    (installed / "__init__.py").write_text(init_source, encoding="utf-8")
    return source, installed_root


def _run_freshness_check(monkeypatch, source: Path, installed_root: Path) -> dict[str, object]:
    monkeypatch.setattr("ableton_cli.doctor.remote_script_source_dir", lambda: source)
    monkeypatch.setattr("ableton_cli.doctor.AbletonClient", lambda settings: _ClientStub())
    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=15000,
            log_level="INFO",
            log_file=None,
            protocol_version=3,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(candidates=[str(installed_root)]),
        plugin_health=PluginHealth(enabled=True),
    )
    return {item["name"]: item for item in result["checks"]}


def test_doctor_passes_when_installed_remote_script_matches_package(
    monkeypatch, tmp_path: Path
) -> None:
    source, installed_root = _install_fake_remote_script(tmp_path)

    check = _run_freshness_check(monkeypatch, source, installed_root)["remote_script_up_to_date"]

    assert check["status"] == "PASS"


def test_doctor_warns_when_installed_remote_script_is_stale(monkeypatch, tmp_path: Path) -> None:
    source, installed_root = _install_fake_remote_script(tmp_path)
    (source / "new_module.py").write_text("y = 2\n", encoding="utf-8")
    (installed_root / "AbletonCliRemote" / "__init__.py").write_text("x = 0\n", encoding="utf-8")

    check = _run_freshness_check(monkeypatch, source, installed_root)["remote_script_up_to_date"]

    assert check["status"] == "WARN"
    assert "install-remote-script --yes" in (check["hint"] or "")
    assert check["details"]["stale_paths"][0]["missing"] == ["new_module.py"]
    assert check["details"]["stale_paths"][0]["changed"] == ["__init__.py"]


def test_doctor_reports_live_recovery_dialog_when_remote_is_unreachable(monkeypatch) -> None:
    from ableton_cli.live_dialog import LiveDialog

    monkeypatch.setattr("ableton_cli.doctor.AbletonClient", lambda settings: _ClientStub())
    monkeypatch.setattr(
        "ableton_cli.doctor.read_live_dialog",
        lambda: LiveDialog("Live unexpectedly quit. Recover your work?", ("No", "Yes")),
    )

    result = run_doctor(
        Settings(
            host="127.0.0.1",
            port=8765,
            timeout_ms=2000,
            log_level="INFO",
            log_file=None,
            protocol_version=2,
            config_path="/tmp/not-found.toml",
        ),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )

    checks = {item["name"]: item for item in result["checks"]}
    assert checks["live_dialog"]["status"] == "FAIL"
    assert "live-dialog recover" in checks["live_dialog"]["hint"]
    assert checks["live_dialog"]["details"]["recovery"] is True


def test_doctor_reports_unreadable_remote_script_files(monkeypatch, tmp_path) -> None:  # noqa: ANN001
    from ableton_cli import doctor

    def unreadable(_root):  # noqa: ANN001, ANN202
        raise PermissionError("denied")

    monkeypatch.setattr(doctor, "_remote_script_snapshot", unreadable)
    check = doctor._remote_script_freshness_check([str(tmp_path)])  # noqa: SLF001

    assert (check.name, check.status) == ("remote_script_up_to_date", "FAIL")
    assert "denied" in check.details["error"]


def test_doctor_closes_its_connection(monkeypatch) -> None:  # noqa: ANN001
    closed = []
    client = _ClientStub()
    client.transport = SimpleNamespace(close=lambda: closed.append(True))
    monkeypatch.setattr("ableton_cli.doctor.AbletonClient", lambda settings: client)
    monkeypatch.setattr("ableton_cli.doctor.read_live_dialog", lambda: None)

    run_doctor(
        Settings(),
        platform_paths=_PlatformPathsStub(),
        plugin_health=PluginHealth(enabled=True),
    )

    assert closed == [True]
