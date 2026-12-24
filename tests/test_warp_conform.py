from __future__ import annotations

import pytest

from ableton_cli.errors import AppError
from ableton_cli.warp_conform import conform_session_clip_warp


@pytest.mark.parametrize("bpm", [float("nan"), float("inf"), 0, -1, "fast", None])
def test_conform_rejects_a_bad_bpm_before_touching_live(bpm: object) -> None:
    for bpms in ((bpm, 120.0), (120.0, bpm)):
        with pytest.raises(AppError) as exc:
            conform_session_clip_warp(
                None,
                track=0,
                clip=0,
                source_bpm=bpms[0],
                target_bpm=bpms[1],
                profile="vocal",
                markers="none",
                verify=False,
                force_large_stretch=False,
            )
        assert exc.value.error_code == "INVALID_ARGUMENT"
