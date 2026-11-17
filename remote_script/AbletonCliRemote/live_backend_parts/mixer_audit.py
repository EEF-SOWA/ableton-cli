"""One-shot snapshot of the mixer state an audit needs.

The audit itself runs in the CLI. This mixin exists so the CLI can read every
track's fader, pan, sends and output routing in a single round trip instead of
one request per track and per send.
"""

from __future__ import annotations

from typing import Any

from .routing import routing_state


class LiveBackendMixerAuditMixin:
    def mixer_audit(self) -> dict[str, Any]:
        song = self._ctx._song()
        tracks = [
            self._mixer_track_payload(track, index, kind="track")
            for index, track in enumerate(song.tracks)
        ]
        return_tracks = [
            self._mixer_track_payload(track, index, kind="return")
            for index, track in enumerate(getattr(song, "return_tracks", []))
        ]
        master = song.master_track.mixer_device
        return {
            "master": {
                "volume": float(master.volume.value),
                "panning": float(master.panning.value),
            },
            "tracks": tracks,
            "return_tracks": return_tracks,
        }

    def _mixer_track_payload(self, track: Any, index: int, *, kind: str) -> dict[str, Any]:
        mixer = track.mixer_device
        return {
            "index": index,
            "stable_ref": self._ctx._track_stable_ref(track, index=index),
            "name": str(getattr(track, "name", "")),
            "kind": kind,
            "is_group": bool(getattr(track, "is_foldable", False)),
            "volume": float(mixer.volume.value),
            "panning": float(mixer.panning.value),
            "mute": bool(getattr(track, "mute", False)),
            "solo": bool(getattr(track, "solo", False)),
            "sends": _send_payloads(mixer),
            "output": routing_state(track, "output", subject="track")["current"],
            "device_count": len(list(getattr(track, "devices", []))),
        }


def _send_payloads(mixer: Any) -> list[dict[str, Any]]:
    sends = []
    for index, send in enumerate(getattr(mixer, "sends", [])):
        sends.append(
            {
                "index": index,
                "name": str(getattr(send, "name", "")),
                "value": float(send.value),
            }
        )
    return sends
