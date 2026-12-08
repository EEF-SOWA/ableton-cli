"""LOM client methods. Each takes its target as one dict instead of nine selector arguments.

The remote payload is the target's keys plus the method's own arguments, which is what the
Remote Script's lom handlers read.
"""

from __future__ import annotations

from typing import Any


class _AbletonClientLomMixin:
    def lom_get(self, target: dict[str, Any]) -> dict[str, Any]:
        return self._call("lom_get", dict(target))

    def lom_describe(self, target: dict[str, Any]) -> dict[str, Any]:
        return self._call("lom_describe", dict(target))

    def lom_set(self, target: dict[str, Any], prop: str, value: Any) -> dict[str, Any]:
        return self._call("lom_set", {**target, "prop": prop, "value": value})

    def lom_call(self, target: dict[str, Any], method: str, args: list[Any]) -> dict[str, Any]:
        return self._call("lom_call", {**target, "method": method, "args": args})

    def lom_query(self, target: dict[str, Any], method: str, args: list[Any]) -> dict[str, Any]:
        return self._call("lom_query", {**target, "method": method, "args": args})
