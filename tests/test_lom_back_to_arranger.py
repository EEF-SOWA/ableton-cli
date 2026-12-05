from __future__ import annotations

from types import SimpleNamespace as NS

from remote_script.AbletonCliRemote.live_backend import LiveBackend
from remote_script.AbletonCliRemote.live_backend_parts.lom_tables import PROPS
from tests.test_live_backend import _SurfaceStub


def test_back_to_arranger_is_writable_on_song_and_track() -> None:
    for kind in ("song", "track"):
        prop = PROPS[kind]["back_to_arranger"]
        assert prop.kind == "bool" and not prop.read_only and not prop.undo


def test_lom_set_clears_a_tracks_back_to_arrangement() -> None:
    surface = _SurfaceStub()
    track = NS(name="Take", back_to_arranger=True)
    surface.song().tracks.append(track)
    backend = LiveBackend(surface)
    index = len(surface.song().tracks) - 1

    backend.lom_set({"kind": "track", "track": index}, "back_to_arranger", False)

    assert track.back_to_arranger is False
