"""Gain-staging audit computed from a ``mixer_audit`` snapshot.

Live exposes faders as normalized ``0.0``-``1.0`` values, not decibels, and the
fader law that maps one to the other is not published. The audit therefore
compares every fader against a configurable unity reference — ``0.85`` is
Live's 0 dB fader position — instead of inventing a dB conversion.
"""

from __future__ import annotations

from typing import Any

#: Live's 0 dB fader position for track, return and master volumes.
UNITY_VOLUME = 0.85

#: Fader values this close to the reference are treated as being on it.
DEFAULT_TOLERANCE = 0.01

_SEVERITY_ORDER = {"error": 0, "warning": 1, "info": 2}


class MixAuditError(ValueError):
    """Raised for an unusable unity reference or tolerance."""


def audit_mix(
    payload: dict[str, Any],
    *,
    unity_volume: float = UNITY_VOLUME,
    tolerance: float = DEFAULT_TOLERANCE,
) -> dict[str, Any]:
    """Return findings plus a compact mixer table for ``payload``.

    ``payload`` is the result of the remote ``mixer_audit`` command: ``master``
    with ``volume``/``panning``, and ``tracks``/``return_tracks`` lists whose
    entries carry ``volume``, ``panning``, ``sends`` and ``output``.
    """
    _validate_reference(unity_volume, tolerance)
    tracks, return_tracks, master = _payload_parts(payload)
    findings = _collect_findings(tracks, return_tracks, master, unity_volume, tolerance)
    return {
        "summary": _summary(findings, tracks, return_tracks, unity_volume, tolerance),
        "master": master,
        "tracks": [_track_row(track) for track in tracks],
        "return_tracks": [_track_row(track) for track in return_tracks],
        "findings": findings,
    }


def _payload_parts(
    payload: dict[str, Any],
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], dict[str, Any]]:
    return (
        list(payload.get("tracks") or []),
        list(payload.get("return_tracks") or []),
        dict(payload.get("master") or {}),
    )


def _collect_findings(
    tracks: list[dict[str, Any]],
    return_tracks: list[dict[str, Any]],
    master: dict[str, Any],
    unity_volume: float,
    tolerance: float,
) -> list[dict[str, Any]]:
    findings = _master_findings(master, unity_volume, tolerance)
    for track in (*tracks, *return_tracks):
        findings.extend(_track_findings(track, unity_volume, tolerance))
    findings.extend(_solo_findings(tracks))
    findings.extend(_mute_findings(tracks))
    findings.extend(_unused_return_findings(return_tracks, tracks))
    findings.sort(key=_finding_order)
    return findings


def _summary(
    findings: list[dict[str, Any]],
    tracks: list[dict[str, Any]],
    return_tracks: list[dict[str, Any]],
    unity_volume: float,
    tolerance: float,
) -> dict[str, Any]:
    counts = _severity_counts(findings)
    return {
        "track_count": len(tracks),
        "return_track_count": len(return_tracks),
        "finding_count": len(findings),
        "error_count": counts["error"],
        "warning_count": counts["warning"],
        "info_count": counts["info"],
        "unity_volume": unity_volume,
        "tolerance": tolerance,
        "soloed_track_count": sum(1 for track in tracks if track.get("solo")),
        "muted_track_count": sum(1 for track in tracks if track.get("mute")),
    }


def validate_reference(unity_volume: float, tolerance: float) -> None:
    """Raise :class:`MixAuditError` when the reference cannot be used."""
    if not 0.0 <= unity_volume <= 1.0:
        raise MixAuditError(f"unity_volume must be in [0.0, 1.0], got {unity_volume}")
    if not 0.0 <= tolerance <= 1.0:
        raise MixAuditError(f"tolerance must be in [0.0, 1.0], got {tolerance}")


def _validate_reference(unity_volume: float, tolerance: float) -> None:
    validate_reference(unity_volume, tolerance)


def _master_findings(
    master: dict[str, Any],
    unity_volume: float,
    tolerance: float,
) -> list[dict[str, Any]]:
    volume = _float_or_none(master.get("volume"))
    if volume is None or not _above(volume, unity_volume, tolerance):
        return []
    return [
        {
            "code": "MASTER_ABOVE_UNITY",
            "severity": "warning",
            "message": (
                f"master fader is at {volume:.3f}, above the {unity_volume:.2f} "
                "unity reference; the mix is being pushed at the output stage"
            ),
            "track_index": None,
            "track_name": "Master",
            "track_kind": "master",
            "value": volume,
        }
    ]


def _track_findings(
    track: dict[str, Any],
    unity_volume: float,
    tolerance: float,
) -> list[dict[str, Any]]:
    findings: list[dict[str, Any]] = []
    volume = _float_or_none(track.get("volume"))
    if volume is not None and _above(volume, unity_volume, tolerance):
        findings.append(
            _finding(
                "TRACK_ABOVE_UNITY",
                "warning",
                f"{_label(track)} fader is at {volume:.3f}, above the "
                f"{unity_volume:.2f} unity reference",
                track,
                volume,
            )
        )
    for send in track.get("sends") or []:
        value = _float_or_none(send.get("value"))
        if value is None or not _above(value, unity_volume, tolerance):
            continue
        findings.append(
            _finding(
                "SEND_ABOVE_UNITY",
                "warning",
                f"{_label(track)} send {send.get('name') or send.get('index')} is at "
                f"{value:.3f}, above the {unity_volume:.2f} unity reference",
                track,
                value,
            )
        )
    return findings


def _solo_findings(tracks: list[dict[str, Any]]) -> list[dict[str, Any]]:
    soloed = [track for track in tracks if track.get("solo")]
    if not soloed:
        return []
    names = ", ".join(_label(track) for track in soloed)
    return [
        {
            "code": "SOLO_ACTIVE",
            "severity": "info",
            "message": f"solo is active on {len(soloed)} track(s): {names}",
            "track_index": None,
            "track_name": None,
            "track_kind": None,
            "value": len(soloed),
        }
    ]


def _mute_findings(tracks: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [
        _finding(
            "TRACK_MUTED",
            "info",
            f"{_label(track)} is muted",
            track,
            1.0,
        )
        for track in tracks
        if track.get("mute")
    ]


def _unused_return_findings(
    return_tracks: list[dict[str, Any]],
    tracks: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    findings: list[dict[str, Any]] = []
    for index, return_track in enumerate(return_tracks):
        if _return_receives_sends(index, tracks):
            continue
        findings.append(
            _finding(
                "RETURN_UNUSED",
                "info",
                f"return track {_label(return_track)} receives no sends from any track",
                return_track,
                0.0,
            )
        )
    return findings


def _return_receives_sends(index: int, tracks: list[dict[str, Any]]) -> bool:
    return any(
        int(send.get("index", -1)) == index and (_float_or_none(send.get("value")) or 0.0) > 0.0
        for track in tracks
        for send in track.get("sends") or []
    )


def _track_row(track: dict[str, Any]) -> dict[str, Any]:
    sends = track.get("sends") or []
    output = track.get("output") or {}
    return {
        "index": track.get("index"),
        "stable_ref": track.get("stable_ref"),
        "name": track.get("name"),
        "kind": track.get("kind"),
        "is_group": bool(track.get("is_group")),
        "volume": track.get("volume"),
        "panning": track.get("panning"),
        "mute": bool(track.get("mute")),
        "solo": bool(track.get("solo")),
        "max_send": max(
            (_float_or_none(send.get("value")) or 0.0 for send in sends),
            default=0.0,
        ),
        "output_type": output.get("type"),
        "device_count": track.get("device_count", 0),
    }


def _finding(
    code: str,
    severity: str,
    message: str,
    track: dict[str, Any],
    value: float,
) -> dict[str, Any]:
    return {
        "code": code,
        "severity": severity,
        "message": message,
        "track_index": track.get("index"),
        "track_name": track.get("name"),
        "track_kind": track.get("kind"),
        "value": value,
    }


def _finding_order(finding: dict[str, Any]) -> tuple[int, int, str]:
    index = finding.get("track_index")
    return (
        _SEVERITY_ORDER.get(str(finding.get("severity")), 9),
        -1 if index is None else int(index),
        str(finding.get("code")),
    )


def _severity_counts(findings: list[dict[str, Any]]) -> dict[str, int]:
    counts = {"error": 0, "warning": 0, "info": 0}
    for finding in findings:
        severity = str(finding.get("severity"))
        if severity in counts:
            counts[severity] += 1
    return counts


def _label(track: dict[str, Any]) -> str:
    name = track.get("name") or f"track {track.get('index')}"
    kind = track.get("kind")
    return f"{name} ({kind})" if kind else str(name)


def _above(value: float, unity_volume: float, tolerance: float) -> bool:
    return value > unity_volume + tolerance


def _float_or_none(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)
