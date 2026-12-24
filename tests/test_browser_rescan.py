from __future__ import annotations

from remote_script.AbletonCliRemote.live_backend import LiveBackend


def test_backend_rescan_clears_cached_search_index() -> None:
    backend = LiveBackend(object())
    cache = backend.context._browser_search_index_cache
    cache["__all__"] = [{"name": "Stale Plugin"}]

    result = backend.invalidate_browser_cache()

    assert result == {"invalidated_keys": 1}
    assert cache == {}
