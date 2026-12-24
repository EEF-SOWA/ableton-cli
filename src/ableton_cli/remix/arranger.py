from __future__ import annotations

from pathlib import Path
from typing import Any

from .assets import find_asset
from .manifest import load_manifest, remix_error, resolve_manifest_path, save_manifest
from .templates import template_sections

BEATS_PER_BAR = 4.0
DEFAULT_TRACK_INDEX = 2
# What generate_plan writes; a manifest is an editable file, so nothing else may reach Live.
_PLAN_STEP_NAME = "arrangement_clip_create"


def _section_length_beats(section: dict[str, Any]) -> float:
    return (int(section["end_bar"]) - int(section["start_bar"]) + 1) * BEATS_PER_BAR


def _section_start_beat(section: dict[str, Any]) -> float:
    return (int(section["start_bar"]) - 1) * BEATS_PER_BAR


def _target_track(manifest: dict[str, Any], asset_role: str) -> tuple[int, list[dict[str, str]]]:
    """The track the plan writes to, and a warning when the manifest does not name one."""
    track_refs = dict(manifest.get("ableton_track_refs", {}))
    track = track_refs.get(asset_role, track_refs.get("default_audio_track"))
    if track is None:
        message = (
            f"No track is set for {asset_role!r}, so the plan targets track index "
            f"{DEFAULT_TRACK_INDEX}. Set ableton_track_refs.{asset_role} in the manifest "
            "to change it."
        )
        return DEFAULT_TRACK_INDEX, [{"code": "default_target_track", "message": message}]
    if type(track) is not int or track < 0:
        raise remix_error(
            message=f"ableton_track_refs has no valid track index for {asset_role!r}: {track!r}",
            hint="Use a 0-based track index such as 2.",
        )
    return track, []


def generate_plan(
    project: str | Path,
    *,
    style: str,
    bars: str | None = None,
    length: str = "full",
) -> dict[str, Any]:
    manifest_path = resolve_manifest_path(project)
    manifest = load_manifest(manifest_path)
    source_sections = list(manifest.get("sections", []))
    planned_sections = (
        source_sections if source_sections and bars is None else template_sections(style, bars)
    )
    asset_role = "instrumental"
    try:
        primary_asset = find_asset(manifest, asset_role)
    except Exception:
        asset_role = "vocal"
        primary_asset = find_asset(manifest, asset_role)
    track, warnings = _target_track(manifest, asset_role)
    steps = [
        {
            "name": _PLAN_STEP_NAME,
            "args": {
                "track": track,
                "start_time": _section_start_beat(section),
                "length": _section_length_beats(section),
                "audio_path": primary_asset["path"],
            },
            "label": section["name"],
        }
        for section in planned_sections
    ]
    plan = {
        "style": style,
        "length": length,
        "sections": planned_sections,
        "asset_role": asset_role,
        "steps": steps,
        "step_count": len(steps),
        "warnings": warnings,
    }
    manifest["arrangement_plan"] = plan
    save_manifest(manifest_path, manifest)
    return plan


def planned_steps(manifest: dict[str, Any]) -> dict[str, Any]:
    """Read the stored arrangement plan.

    Deliberately knows nothing about ``--dry-run`` or ``--yes``: executing
    the steps is the command layer's job, and a function that accepted a
    ``dry_run`` flag it then ignored made it look otherwise.
    """
    plan = manifest.get("arrangement_plan")
    if not isinstance(plan, dict):
        raise remix_error(
            message="arrangement_plan is missing",
            hint="Run 'ableton-cli remix plan' before apply.",
        )
    steps = plan.get("steps", [])
    if not isinstance(steps, list):
        raise remix_error(
            message="arrangement_plan.steps must be a list",
            hint="Run 'ableton-cli remix plan' again.",
        )
    for index, step in enumerate(steps):
        name = step.get("name") if isinstance(step, dict) else None
        if name != _PLAN_STEP_NAME:
            raise remix_error(
                message=f"arrangement_plan step {index} is not allowed: {name!r}",
                hint=(
                    f"remix apply runs only {_PLAN_STEP_NAME} steps. "
                    "Run 'ableton-cli remix plan' again."
                ),
            )
    return {
        "style": plan.get("style"),
        "step_count": len(steps),
        "steps": steps,
        "warnings": plan.get("warnings", []),
    }


def export_plan(project: str | Path, *, target: str | Path) -> dict[str, Any]:
    manifest_path = resolve_manifest_path(project)
    manifest = load_manifest(manifest_path)
    target_path = Path(target).expanduser()
    if not target_path.is_absolute():
        raise remix_error(
            message=f"target must be absolute, got {str(target_path)!r}",
            hint="Pass an absolute path to --target.",
        )
    return {
        "project": str(manifest_path),
        "target": str(target_path.resolve()),
        "can_export_via_live_api": False,
        "manual_steps": [
            "Open Ableton Live Export Audio/Video.",
            "Set the render range to the planned arrangement.",
            "Render to the target path.",
        ],
        "arrangement_step_count": len((manifest.get("arrangement_plan") or {}).get("steps", [])),
    }
