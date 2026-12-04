"""Replace arrangement locators in a Live Set."""

from __future__ import annotations

import math
import xml.etree.ElementTree as ET
from typing import Any

from ...errors import AppError, ErrorCode, ExitCode
from ..document import LiveSetDocument
from ..model import require


def _invalid(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def _validate_locators(locators: list[dict[str, Any]]) -> list[tuple[float, str]]:
    validated: list[tuple[float, str]] = []
    for idx, item in enumerate(locators):
        if not isinstance(item, dict) or set(item.keys()) != {"time", "name"}:
            raise _invalid(
                f"locators[{idx}] must have exactly 'time' and 'name'",
                "Pass JSON objects like {time: 0, name: Intro}.",
            )
        raw_time = item["time"]
        raw_name = item["name"]
        if (
            not isinstance(raw_time, (int, float))
            or isinstance(raw_time, bool)
            or not math.isfinite(raw_time)
            or raw_time < 0
        ):
            raise _invalid(
                f"locators[{idx}].time must be a finite number >= 0",
                "Use non-negative beat times.",
            )
        if not isinstance(raw_name, str) or not raw_name.strip():
            raise _invalid(
                f"locators[{idx}].name must be a non-empty string",
                "Pass a non-empty locator name.",
            )
        validated.append((float(raw_time), raw_name.strip()))
    validated.sort(key=lambda pair: pair[0])
    return validated


def _locator_container(document: LiveSetDocument) -> ET.Element:
    locators_parent = document.live_set.find("Locators")
    if locators_parent is None:
        locators_parent = ET.SubElement(document.live_set, "Locators")
    container = locators_parent.find("Locators")
    if container is None:
        container = ET.SubElement(locators_parent, "Locators")
    return container


def replace_locators(document: LiveSetDocument, locators: list[dict[str, Any]]) -> dict[str, Any]:
    validated = _validate_locators(locators)
    container = _locator_container(document)
    replaced_count = len(list(container))
    for child in list(container):
        container.remove(child)
    for idx, (time, name) in enumerate(validated):
        loc = ET.SubElement(container, "Locator", Id=str(idx))
        ET.SubElement(loc, "Time", Value=str(int(time)) if time.is_integer() else repr(time))
        ET.SubElement(loc, "Name", Value=name)
    require(document, document.live_set, "Locators/Locators", where="")
    return {
        "locator_count": len(validated),
        "replaced_count": replaced_count,
        "locators": [{"time": time, "name": name} for time, name in validated],
    }
