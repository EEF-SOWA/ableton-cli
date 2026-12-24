from __future__ import annotations

import os
import shutil
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from .errors import AppError, ErrorCode, ExitCode
from .platform_paths import PlatformPaths

REMOTE_SCRIPT_DIR_NAME = "AbletonCliRemote"
REMOTE_SCRIPT_CONFIG_FILENAME = "remote_config.json"
# Sibling of "Remote Scripts": Live imports every folder inside "Remote Scripts" as a
# control surface, so backups placed there fail to import on every launch.
REMOTE_SCRIPT_BACKUP_DIR_NAME = "Remote Script Backups"
SKILL_DIR_NAME = "ableton-cli"
SKILL_FILE_NAME = "SKILL.md"
CODEX_HOME_ENV_VAR = "CODEX_HOME"

_PACKAGE_DIR = Path(__file__).resolve().parent
_BUNDLED_DIR = _PACKAGE_DIR / "_bundled"
_REPO_ROOT = _PACKAGE_DIR.parents[1]


def _first_existing(candidates: list[Path]) -> Path:
    for candidate in candidates:
        if candidate.exists():
            return candidate
    return candidates[-1]


def remote_script_source_dir() -> Path:
    return _first_existing(
        [
            _BUNDLED_DIR / "remote_script" / REMOTE_SCRIPT_DIR_NAME,
            _REPO_ROOT / "remote_script" / REMOTE_SCRIPT_DIR_NAME,
        ]
    )


def _select_target_roots(candidates: list[Path]) -> list[Path]:
    existing = [candidate for candidate in candidates if candidate.exists()]
    if existing:
        return existing

    for candidate in candidates:
        if candidate.parent.exists():
            return [candidate]

    joined = "\n".join(str(candidate) for candidate in candidates)
    raise AppError(
        error_code=ErrorCode.INSTALL_TARGET_NOT_FOUND,
        message="Could not locate Ableton Remote Scripts directory",
        hint=f"Create one of these directories or set up Ableton User Library:\n{joined}",
        exit_code=ExitCode.EXECUTION_FAILED,
    )


def _new_backup_path(target_root: Path) -> Path:
    timestamp = datetime.now(UTC).strftime("%Y%m%d%H%M%S")
    base = target_root.parent / REMOTE_SCRIPT_BACKUP_DIR_NAME
    path = base / f"{REMOTE_SCRIPT_DIR_NAME}.backup-{timestamp}"
    suffix = 0
    while os.path.lexists(path):
        suffix += 1
        path = base / f"{REMOTE_SCRIPT_DIR_NAME}.backup-{timestamp}-{suffix}"
    return path


def _copy_remote_script(source: Path, target: Path, backup_path: Path | None) -> None:
    """Install ``source``; on failure put ``backup_path`` back so Live keeps a working script."""
    try:
        shutil.copytree(source, target, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        # The source ships no config, so an update would reset the port and token.
        if backup_path is not None:
            carried_config = backup_path / REMOTE_SCRIPT_CONFIG_FILENAME
            if carried_config.exists():
                shutil.copyfile(carried_config, target / REMOTE_SCRIPT_CONFIG_FILENAME)
    except BaseException:
        if target.exists():
            shutil.rmtree(target)
        if backup_path is not None:
            shutil.move(str(backup_path), str(target))
        raise


def _install_failed(target: Path, backup_path: Path | None, exc: OSError) -> AppError:
    details: dict[str, Any] = {"target": str(target), "error": str(exc)}
    if backup_path is not None and os.path.lexists(backup_path):
        # Only left there when putting the previous script back failed as well.
        details["backup"] = str(backup_path)
    return AppError(
        error_code=ErrorCode.REMOTE_SCRIPT_NOT_INSTALLED,
        message=f"Remote Script could not be installed: {target}",
        hint="Check the permissions and free space of the Remote Scripts folder, then retry.",
        exit_code=ExitCode.REMOTE_SCRIPT_NOT_DETECTED,
        details=details,
    )


def install_remote_script(
    *,
    dry_run: bool,
    yes: bool,
    platform_paths: PlatformPaths,
) -> dict[str, Any]:
    del yes  # reserved for explicit confirmation flows; command stays non-interactive.

    source = remote_script_source_dir()
    if not source.exists():
        raise AppError(
            error_code=ErrorCode.REMOTE_SCRIPT_NOT_INSTALLED,
            message=f"Remote Script source not found: {source}",
            hint="Reinstall ableton-cli package including remote_script assets.",
            exit_code=ExitCode.REMOTE_SCRIPT_NOT_DETECTED,
        )

    candidates = platform_paths.remote_script_candidate_dirs()
    target_roots = _select_target_roots(candidates)

    targets: list[str] = []
    backups: list[str] = []
    action = "install"

    for target_root in target_roots:
        target = target_root / REMOTE_SCRIPT_DIR_NAME
        backup_path: Path | None = None
        # lexists: a dangling symlink is in the way too.
        if os.path.lexists(target):
            action = "update"
            backup_path = _new_backup_path(target_root)
            backups.append(str(backup_path))

        if not dry_run:
            try:
                target_root.mkdir(parents=True, exist_ok=True)
                if backup_path is not None:
                    backup_path.parent.mkdir(parents=True, exist_ok=True)
                    shutil.move(str(target), str(backup_path))
                _copy_remote_script(source, target, backup_path)
            except OSError as exc:
                raise _install_failed(target, backup_path, exc) from exc

        targets.append(str(target))

    return {
        "action": action,
        "dry_run": dry_run,
        "target": targets[0],
        "targets": targets,
        "backup": backups[0] if backups else None,
        "backups": backups,
        "candidates": [str(path) for path in candidates],
    }


def skill_source_file() -> Path:
    return _first_existing(
        [
            _BUNDLED_DIR / "skills" / SKILL_DIR_NAME / SKILL_FILE_NAME,
            _REPO_ROOT / "skills" / SKILL_DIR_NAME / SKILL_FILE_NAME,
        ]
    )


def _resolve_codex_home(codex_home: Path | None) -> Path:
    if codex_home is not None:
        return codex_home

    raw_value = os.environ.get(CODEX_HOME_ENV_VAR)
    if raw_value is None or not raw_value.strip():
        raise AppError(
            error_code=ErrorCode.CONFIG_INVALID,
            message=f"{CODEX_HOME_ENV_VAR} is not set",
            hint=f"Set {CODEX_HOME_ENV_VAR} before running install-skill.",
            exit_code=ExitCode.CONFIG_INVALID,
        )
    return Path(raw_value)


def _resolve_claude_home(*, claude_home: Path | None, platform_paths: PlatformPaths) -> Path:
    if claude_home is not None:
        return claude_home
    return platform_paths.claude_home_dir()


def _resolve_cursor_home(*, cursor_home: Path | None, platform_paths: PlatformPaths) -> Path:
    if cursor_home is not None:
        return cursor_home
    return platform_paths.cursor_home_dir()


def _resolve_skill_home(
    *,
    platform_paths: PlatformPaths,
    target: str,
    codex_home: Path | None,
    claude_home: Path | None,
    cursor_home: Path | None,
) -> Path:
    if target == "codex":
        return _resolve_codex_home(codex_home)
    if target == "claude":
        return _resolve_claude_home(claude_home=claude_home, platform_paths=platform_paths)
    if target == "cursor":
        return _resolve_cursor_home(cursor_home=cursor_home, platform_paths=platform_paths)
    raise AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=f"target must be one of: codex, claude, cursor (got {target!r})",
        hint="Use --target codex, --target claude, or --target cursor.",
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


@dataclass(frozen=True, slots=True)
class PluginSkill:
    """A skill directory shipped by a loaded plugin; installed next to the core skill."""

    plugin: str
    path: Path


def install_skill(
    *,
    dry_run: bool,
    yes: bool,
    platform_paths: PlatformPaths,
    target: str = "codex",
    codex_home: Path | None = None,
    claude_home: Path | None = None,
    cursor_home: Path | None = None,
    plugin_skills: Sequence[PluginSkill] = (),
) -> dict[str, Any]:
    del yes  # reserved for explicit confirmation flows; command stays non-interactive.

    source = skill_source_file()
    if not source.exists():
        raise AppError(
            error_code=ErrorCode.SKILL_SOURCE_NOT_FOUND,
            message=f"Skill source not found: {source}",
            hint="Reinstall ableton-cli package including skills assets.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )

    resolved_home = _resolve_skill_home(
        platform_paths=platform_paths,
        target=target,
        codex_home=codex_home,
        claude_home=claude_home,
        cursor_home=cursor_home,
    )
    target_path = resolved_home / "skills" / SKILL_DIR_NAME / SKILL_FILE_NAME
    _reject_skill_name_collisions(plugin_skills)
    action = _copy_skill(source, target_path, dry_run=dry_run)
    plugin_results = _plugin_skill_results(
        plugin_skills,
        resolved_home=resolved_home,
        dry_run=dry_run,
    )

    return {
        "action": action,
        "dry_run": dry_run,
        "target_type": target,
        "source": str(source),
        "target": str(target_path),
        "home": str(resolved_home),
        "plugin_skills": plugin_results,
    }


def _reject_skill_name_collisions(plugin_skills: Sequence[PluginSkill]) -> None:
    """Two skills in one directory would silently overwrite each other's SKILL.md."""
    # casefold: the default macOS and Windows file systems ignore case.
    owners = {SKILL_DIR_NAME.casefold(): "ableton-cli"}
    for skill in plugin_skills:
        key = skill.path.name.casefold()
        if key in owners:
            raise AppError(
                error_code=ErrorCode.PLUGIN_LOAD_FAILED,
                message=(
                    f"Skill directory {skill.path.name!r} of plugin '{skill.plugin}' is already "
                    f"used by '{owners[key]}'"
                ),
                hint=f"Remove one of them: 'ableton-cli plugins uninstall {skill.plugin}'.",
                exit_code=ExitCode.EXECUTION_FAILED,
                details={"plugin": skill.plugin, "skill": skill.path.name},
            )
        owners[key] = skill.plugin


def _plugin_skill_results(
    plugin_skills: Sequence[PluginSkill],
    *,
    resolved_home: Path,
    dry_run: bool,
) -> list[dict[str, str]]:
    results: list[dict[str, str]] = []
    for skill in plugin_skills:
        source = skill.path / SKILL_FILE_NAME
        target = resolved_home / "skills" / skill.path.name / SKILL_FILE_NAME
        results.append(
            {
                "plugin": skill.plugin,
                "source": str(source),
                "target": str(target),
                "action": _copy_skill(source, target, dry_run=dry_run),
            }
        )
    return results


def _copy_skill(source: Path, target: Path, *, dry_run: bool) -> str:
    action = "update" if target.exists() else "install"
    if not dry_run:
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    return action
