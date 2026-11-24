from __future__ import annotations

#: The command-set hash the CLI expects an installed Remote Script to report.
#:
#: This value is NOT an internal detail. ``doctor`` and ``ping`` compare it
#: against ``command_backend_registry._command_set_hash()`` from the copy of the
#: Remote Script that is already installed in the user's Ableton Live. Changing
#: it is a BREAKING CHANGE: every user must reinstall the Remote Script and
#: restart Live before any command works again.
#:
#: So this constant is deliberately hard-coded rather than recomputed. Pure
#: refactors must leave it untouched. Only edit it together with an intentional,
#: documented change to the set of remote commands.
#: Last changed when ``mixer_audit`` was added: the CLI reads the whole mixer
#: in one round trip, so every installed Remote Script must be reinstalled.
#: Changed again for ``invalidate_browser_cache`` (browser rescan).
#: Changed again for ``tap_tempo``, ``metronome_get``, ``metronome_set`` and
#: ``capture_and_insert_scene``.
#: Changed again for ``clip_color_get`` and ``clip_color_set``.
#: Changed again for ``locators_list``, ``locator_add`` and ``locator_delete``.
#: Changed again for ``song_undo_step`` (group several commands into one undo step).
#: Changed again for ``clip_delete`` and ``scenes_delete`` (destructive deletions).
#: Changed again for the LOM extension: ``lom_get``, ``lom_set``, ``tracks_duplicate``,
#: ``scenes_duplicate``, ``track_stop_clips``, ``track_clip_to_arrangement``,
#: ``clip_duplicate_loop``, ``clip_crop``, ``cue_jump``, ``song_jump_by``,
#: ``song_reenable_automation``, ``chain_insert``, ``rack_variation``,
#: ``rack_macros_randomize``, ``device_parameter_reset``, ``view_select``,
#: ``view_show``, ``view_follow_set``, ``record_state_get``, ``record_set``, ``capture_midi``.
#: Changed again for ``return_track_rename``.
#: Changed again for ``lom_call`` (whitelisted LOM methods and Live.Conversions).
#: Changed again for ``lom_describe`` and ``lom_query``.
EXPECTED_COMMAND_SET_HASH = "451486f5b77cf0c31f124ec2b238f9abdac28498e61b80dca8f18c7c0f782ecc"

#: Size of the remote command set the hash is computed over. Pinned separately
#: so an accidental add+drop that happens to collide is still caught, and so a
#: failure message tells you which direction the set moved.
EXPECTED_REMOTE_COMMAND_COUNT = 214


def test_command_set_hash_is_unchanged() -> None:
    from ableton_cli.capabilities import compute_command_set_hash
    from ableton_cli.command_specs import remote_command_names

    names = remote_command_names()
    assert len(names) == EXPECTED_REMOTE_COMMAND_COUNT
    assert compute_command_set_hash(names) == EXPECTED_COMMAND_SET_HASH


def test_remote_script_registry_reports_the_same_hash() -> None:
    from remote_script.AbletonCliRemote.command_backend_registry import (
        _command_set_hash,
        _supported_command_names,
    )

    assert _command_set_hash(_supported_command_names()) == EXPECTED_COMMAND_SET_HASH
