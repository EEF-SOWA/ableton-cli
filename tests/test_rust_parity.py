from __future__ import annotations

from remote_script.AbletonCliRemote.note_fields import NOTE_FIELD_SPECS
from remote_script.AbletonCliRemote.server import IDEMPOTENCY_KEY_MAX_LENGTH
from tests.rust_sources import idempotency_key_max_length, note_field_specs


def test_note_field_specs_match_the_rust_cli() -> None:
    remote = [
        (spec.name, spec.kind, spec.required, spec.minimum, spec.maximum, spec.exclusive_minimum)
        for spec in NOTE_FIELD_SPECS
    ]
    assert note_field_specs() == remote


def test_note_field_specs_require_the_five_core_fields() -> None:
    required = [spec.name for spec in NOTE_FIELD_SPECS if spec.required]
    assert required == ["pitch", "start_time", "duration", "velocity", "mute"]


def test_idempotency_key_bound_matches_the_rust_cli() -> None:
    assert idempotency_key_max_length() == IDEMPOTENCY_KEY_MAX_LENGTH
