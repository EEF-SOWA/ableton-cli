from __future__ import annotations

from typing import Any

import pytest

from ableton_cli.mix_audit import DEFAULT_TOLERANCE, UNITY_VOLUME, MixAuditError, audit_mix


def _send(index: int, value: float, name: str | None = None) -> dict[str, Any]:
    return {"index": index, "name": name or f"Send {index}", "value": value}


def _track(
    *,
    index: int = 0,
    name: str = "Bass",
    kind: str = "track",
    volume: float = UNITY_VOLUME,
    panning: float = 0.0,
    mute: bool = False,
    solo: bool = False,
    sends: list[dict[str, Any]] | None = None,
    output_type: str | None = "Master",
    device_count: int = 1,
    is_group: bool = False,
) -> dict[str, Any]:
    return {
        "index": index,
        "stable_ref": f"track:{index}",
        "name": name,
        "kind": kind,
        "is_group": is_group,
        "volume": volume,
        "panning": panning,
        "mute": mute,
        "solo": solo,
        "sends": sends or [],
        "output": {"type": output_type, "channel": "1/2"},
        "device_count": device_count,
    }


def _payload(
    *,
    tracks: list[dict[str, Any]] | None = None,
    return_tracks: list[dict[str, Any]] | None = None,
    master_volume: float = UNITY_VOLUME,
) -> dict[str, Any]:
    return {
        "master": {"volume": master_volume, "panning": 0.0},
        "tracks": tracks or [],
        "return_tracks": return_tracks or [],
    }


def _codes(result: dict[str, Any]) -> list[str]:
    return [finding["code"] for finding in result["findings"]]


def test_audit_mix_reports_a_clean_mix_without_findings() -> None:
    result = audit_mix(_payload(tracks=[_track(index=0), _track(index=1, name="Pad")]))

    assert result["findings"] == []
    assert result["summary"]["track_count"] == 2
    assert result["summary"]["finding_count"] == 0
    assert result["summary"]["warning_count"] == 0
    assert result["summary"]["unity_volume"] == UNITY_VOLUME
    assert result["tracks"][0]["name"] == "Bass"


def test_audit_mix_flags_a_track_fader_above_unity() -> None:
    result = audit_mix(_payload(tracks=[_track(volume=0.95)]))

    [finding] = result["findings"]
    assert finding["code"] == "TRACK_ABOVE_UNITY"
    assert finding["severity"] == "warning"
    assert finding["track_index"] == 0
    assert finding["track_name"] == "Bass"
    assert finding["value"] == 0.95
    assert "0.950" in finding["message"]


def test_audit_mix_ignores_faders_within_tolerance_of_unity() -> None:
    result = audit_mix(_payload(tracks=[_track(volume=UNITY_VOLUME + DEFAULT_TOLERANCE)]))

    assert result["findings"] == []


def test_audit_mix_flags_a_send_above_unity() -> None:
    result = audit_mix(
        _payload(tracks=[_track(sends=[_send(0, 0.2, "Reverb"), _send(1, 0.9, "Delay")])])
    )

    [finding] = result["findings"]
    assert finding["code"] == "SEND_ABOVE_UNITY"
    assert "Delay" in finding["message"]
    assert finding["value"] == 0.9


def test_audit_mix_flags_the_master_fader_above_unity() -> None:
    result = audit_mix(_payload(master_volume=0.9))

    [finding] = result["findings"]
    assert finding["code"] == "MASTER_ABOVE_UNITY"
    assert finding["track_kind"] == "master"
    assert finding["track_index"] is None


def test_audit_mix_reports_solo_and_mute_state() -> None:
    result = audit_mix(
        _payload(
            tracks=[
                _track(index=0, name="Lead", solo=True),
                _track(index=1, name="Pad", mute=True),
            ]
        )
    )

    assert _codes(result) == ["SOLO_ACTIVE", "TRACK_MUTED"]
    solo = result["findings"][0]
    assert "Lead" in solo["message"]
    assert solo["value"] == 1
    assert result["summary"]["soloed_track_count"] == 1
    assert result["summary"]["muted_track_count"] == 1


def test_audit_mix_reports_a_return_that_receives_no_sends() -> None:
    result = audit_mix(
        _payload(
            tracks=[_track(sends=[_send(0, 0.3, "Reverb"), _send(1, 0.0, "Delay")])],
            return_tracks=[
                _track(index=0, name="Reverb", kind="return", sends=[]),
                _track(index=1, name="Delay", kind="return", sends=[]),
            ],
        )
    )

    [finding] = result["findings"]
    assert finding["code"] == "RETURN_UNUSED"
    assert finding["track_name"] == "Delay"
    assert finding["track_kind"] == "return"


def test_audit_mix_sorts_findings_by_severity_then_track() -> None:
    result = audit_mix(
        _payload(
            tracks=[
                _track(index=0, name="Bass", mute=True),
                _track(index=1, name="Lead", volume=0.95),
            ]
        )
    )

    assert _codes(result) == ["TRACK_ABOVE_UNITY", "TRACK_MUTED"]
    assert result["summary"]["warning_count"] == 1
    assert result["summary"]["info_count"] == 1


def test_audit_mix_track_rows_carry_the_mixer_surface() -> None:
    result = audit_mix(
        _payload(
            tracks=[
                _track(
                    index=3,
                    name="Keys",
                    panning=-0.25,
                    sends=[_send(0, 0.1), _send(1, 0.4)],
                    device_count=2,
                )
            ]
        )
    )

    [row] = result["tracks"]
    assert row == {
        "index": 3,
        "stable_ref": "track:3",
        "name": "Keys",
        "kind": "track",
        "is_group": False,
        "volume": UNITY_VOLUME,
        "panning": -0.25,
        "mute": False,
        "solo": False,
        "max_send": 0.4,
        "output_type": "Master",
        "device_count": 2,
    }


@pytest.mark.parametrize(
    ("unity_volume", "tolerance"),
    [(1.5, 0.01), (-0.1, 0.01), (0.85, 2.0), (0.85, -0.5)],
)
def test_audit_mix_rejects_an_unusable_reference(unity_volume: float, tolerance: float) -> None:
    with pytest.raises(MixAuditError):
        audit_mix(_payload(), unity_volume=unity_volume, tolerance=tolerance)


def test_audit_mix_accepts_a_custom_unity_reference() -> None:
    result = audit_mix(
        _payload(tracks=[_track(volume=0.7)], master_volume=0.65),
        unity_volume=0.65,
        tolerance=0.0,
    )

    [finding] = result["findings"]
    assert finding["code"] == "TRACK_ABOVE_UNITY"
    assert result["summary"]["unity_volume"] == 0.65
