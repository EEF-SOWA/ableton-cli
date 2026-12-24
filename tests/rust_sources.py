"""Read contract tables out of the Rust CLI source, for parity checks."""

from __future__ import annotations

import re
from pathlib import Path

RUST_SRC = Path(__file__).resolve().parents[1] / "rust" / "app" / "src"


def _table(source: str, name: str) -> str:
    """The body of `const <name>: &[..] = &[ .. ];`."""
    match = re.search(
        rf"const {name}: &\[[^\]]*\] = &\[\n(.*?)^\];", source, re.DOTALL | re.MULTILINE
    )
    assert match is not None, f"no {name} table"
    return match.group(1)


def required_remote_commands() -> set[str]:
    """`required_remote_commands()` of `command_registry.rs`: descriptor targets plus aliases."""
    source = (RUST_SRC / "command_registry.rs").read_text(encoding="utf-8")
    targets = re.findall(r'Some\("(\w+)"\)', _table(source, "COMMAND_DESCRIPTORS"))
    aliases = re.findall(r'"(\w+)"', _table(source, "REMOTE_COMMAND_ALIASES"))
    assert targets and aliases
    return {*targets, *aliases}


def note_field_specs() -> list[tuple[object, ...]]:
    """`NOTE_FIELD_SPECS` of `notes.rs` as (name, kind, required, min, max, exclusive_min)."""
    source = (RUST_SRC / "notes.rs").read_text(encoding="utf-8")

    def bound(text: str) -> float | None:
        return None if text == "None" else float(text.removeprefix("Some(").removesuffix(")"))

    return [
        (name, kind.lower(), required == "true", bound(low), bound(high), exclusive == "true")
        for name, kind, required, low, high, exclusive in re.findall(
            r'name: "(\w+)",\s+kind: FieldKind::(\w+),\s+required: (\w+),\s+'
            r"min: ([^\n]+),\s+max: ([^\n]+),\s+exclusive_min: (\w+),",
            _table(source, "NOTE_FIELD_SPECS"),
        )
    ]


def idempotency_key_max_length() -> int:
    source = (RUST_SRC / "client" / "protocol.rs").read_text(encoding="utf-8")
    match = re.search(r"IDEMPOTENCY_KEY_MAX_LENGTH: usize = (\d+);", source)
    assert match is not None
    return int(match.group(1))
