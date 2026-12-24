//! Remote Script and agent-skill installers, as in `src/ableton_cli/installer.py`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::assets;
use crate::errors::{AppError, ExitCode, Stop};
use crate::output;
use crate::platform_paths::PlatformPaths;
use crate::pystr;

pub const REMOTE_SCRIPT_DIR_NAME: &str = "AbletonCliRemote";
pub const REMOTE_SCRIPT_CONFIG_FILENAME: &str = "remote_config.json";
const REMOTE_SCRIPT_BACKUP_DIR_NAME: &str = "Remote Script Backups";
const SKILL_DIR_NAME: &str = "ableton-cli";
const SKILL_FILE_NAME: &str = "SKILL.md";
const CODEX_HOME_ENV_VAR: &str = "CODEX_HOME";

pub fn select_target_roots(candidates: &[PathBuf]) -> Result<Vec<PathBuf>, AppError> {
    let existing: Vec<PathBuf> = candidates.iter().filter(|p| p.exists()).cloned().collect();
    if !existing.is_empty() {
        return Ok(existing);
    }

    for candidate in candidates {
        if candidate.parent().is_some_and(Path::exists) {
            return Ok(vec![candidate.clone()]);
        }
    }

    let joined = candidates
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    Err(AppError::with_code(
        "INSTALL_TARGET_NOT_FOUND",
        "Could not locate Ableton Remote Scripts directory",
        Some(format!(
            "Create one of these directories or set up Ableton User Library:\n{joined}"
        )),
        ExitCode::ExecutionFailed,
        None,
    ))
}

fn utc_timestamp_compact() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (UTC Gregorian).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}")
}

fn write_bundled_remote_script(target: &Path) -> Result<(), Stop> {
    fs::create_dir_all(target).map_err(|_| Stop::Fallback)?;
    for (rel_path, bytes) in assets::remote_script_files() {
        let dest = target.join(rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|_| Stop::Fallback)?;
        }
        fs::write(&dest, bytes).map_err(|_| Stop::Fallback)?;
    }
    Ok(())
}

pub fn install_remote_script(
    dry_run: bool,
    _yes: bool,
    platform_paths: &PlatformPaths,
) -> Result<Map<String, Value>, Stop> {
    if assets::remote_script_files().is_empty() {
        return Err(AppError::with_code(
            "REMOTE_SCRIPT_NOT_INSTALLED",
            "Remote Script source not found: <bundled>",
            Some("Reinstall ableton-cli package including remote_script assets.".to_string()),
            ExitCode::RemoteScriptNotDetected,
            None,
        )
        .into());
    }

    let candidates = platform_paths.remote_script_candidate_dirs();
    let target_roots = select_target_roots(&candidates)?;

    let mut targets: Vec<String> = Vec::new();
    let mut backups: Vec<String> = Vec::new();
    let mut action = "install";

    for target_root in target_roots {
        let target = target_root.join(REMOTE_SCRIPT_DIR_NAME);
        let mut backup_path: Option<PathBuf> = None;
        if target.exists() {
            action = "update";
            let timestamp = utc_timestamp_compact();
            let parent = target_root.parent().unwrap_or(Path::new("/"));
            let bp = parent
                .join(REMOTE_SCRIPT_BACKUP_DIR_NAME)
                .join(format!("{REMOTE_SCRIPT_DIR_NAME}.backup-{timestamp}"));
            backups.push(bp.to_string_lossy().into_owned());
            backup_path = Some(bp);
        }

        if !dry_run {
            fs::create_dir_all(&target_root).map_err(|_| Stop::Fallback)?;
            if target.exists()
                && let Some(ref bp) = backup_path
            {
                if let Some(bp_parent) = bp.parent() {
                    fs::create_dir_all(bp_parent).map_err(|_| Stop::Fallback)?;
                }
                fs::rename(&target, bp).map_err(|_| Stop::Fallback)?;
            }
            write_bundled_remote_script(&target)?;
            if let Some(ref bp) = backup_path {
                let carried_config = bp.join(REMOTE_SCRIPT_CONFIG_FILENAME);
                if carried_config.exists() {
                    fs::copy(&carried_config, target.join(REMOTE_SCRIPT_CONFIG_FILENAME))
                        .map_err(|_| Stop::Fallback)?;
                }
            }
        }

        targets.push(target.to_string_lossy().into_owned());
    }

    let candidate_strings: Vec<String> = candidates
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();

    Ok(output::object(json!({
        "action": action,
        "dry_run": dry_run,
        "target": targets[0],
        "targets": targets,
        "backup": backups.first().cloned(),
        "backups": backups,
        "candidates": candidate_strings,
    })))
}

fn resolve_skill_home(platform_paths: &PlatformPaths, target: &str) -> Result<PathBuf, Stop> {
    match target {
        "codex" => {
            let raw = std::env::var_os(CODEX_HOME_ENV_VAR);
            let value = match raw {
                Some(v) => v.into_string().map_err(|_| Stop::Fallback)?,
                None => String::new(),
            };
            if pystr::strip(&value).is_empty() {
                return Err(AppError::config_invalid(
                    format!("{CODEX_HOME_ENV_VAR} is not set"),
                    &format!("Set {CODEX_HOME_ENV_VAR} before running install-skill."),
                )
                .into());
            }
            Ok(PathBuf::from(pystr::path_str(&value)))
        }
        "claude" => Ok(platform_paths.claude_home_dir()),
        "cursor" => Ok(platform_paths.cursor_home_dir()),
        _ => Err(AppError::invalid_argument(
            format!(
                "target must be one of: codex, claude, cursor (got {})",
                pystr::repr_str(target)
            ),
            "Use --target codex, --target claude, or --target cursor.",
        )
        .into()),
    }
}

pub fn install_skill(
    dry_run: bool,
    _yes: bool,
    platform_paths: &PlatformPaths,
    target: &str,
) -> Result<Map<String, Value>, Stop> {
    let source_bytes = assets::skill_md_bytes();
    if source_bytes.is_empty() {
        return Err(AppError::with_code(
            "SKILL_SOURCE_NOT_FOUND",
            "Skill source not found: <bundled>",
            Some("Reinstall ableton-cli package including skills assets.".to_string()),
            ExitCode::ExecutionFailed,
            None,
        )
        .into());
    }

    let resolved_home = resolve_skill_home(platform_paths, target)?;
    let target_path = resolved_home
        .join("skills")
        .join(SKILL_DIR_NAME)
        .join(SKILL_FILE_NAME);
    let action = if target_path.exists() {
        "update"
    } else {
        "install"
    };
    refuse_linked_target(&target_path)?;
    // A target linked to the checkout would get build-time bytes over newer edits;
    // Python's shutil.copyfile refuses the same file too.
    if is_same_file(&target_path, Path::new(&assets::skill_source_label())) {
        return Err(AppError::invalid_argument(
            format!(
                "Skill target is the source file: {}",
                target_path.to_string_lossy()
            ),
            "The target already links to the checkout SKILL.md; remove the link to install a copy.",
        )
        .into());
    }
    if !dry_run {
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|_| Stop::Fallback)?;
        }
        fs::write(&target_path, source_bytes).map_err(|_| Stop::Fallback)?;
    }

    Ok(output::object(json!({
        "action": action,
        "dry_run": dry_run,
        "target_type": target,
        "source": assets::skill_source_label(),
        "target": target_path.to_string_lossy().into_owned(),
        "home": resolved_home.to_string_lossy().into_owned(),
        "plugin_skills": [],
    })))
}

/// Writing through a linked `SKILL.md`, or a linked skill folder, would overwrite the file it points
/// to, such as a checkout's; release builds do not know the checkout path, so any link is refused.
fn refuse_linked_target(target_path: &Path) -> Result<(), AppError> {
    let folder = target_path.parent().unwrap_or(target_path);
    match [target_path, folder].into_iter().find(|p| p.is_symlink()) {
        Some(link) => Err(AppError::invalid_argument(
            format!("Skill target is a symbolic link: {}", link.display()),
            "Remove the link to install a copy.",
        )),
        None => Ok(()),
    }
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_same_file_follows_symlinks() {
        let dir =
            std::env::temp_dir().join(format!("ableton-cli-same-file-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("SKILL.md");
        let link = dir.join("link.md");
        fs::write(&source, "x").unwrap();
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&source, &link).unwrap();
        assert!(is_same_file(&link, &source));
        assert!(!is_same_file(&dir.join("missing.md"), &source));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn linked_skill_targets_are_refused() {
        let dir = std::env::temp_dir().join(format!("ableton-cli-linked-{}", std::process::id()));
        let checkout = dir.join("checkout");
        let plain = dir.join("plain");
        fs::create_dir_all(&checkout).unwrap();
        fs::create_dir_all(&plain).unwrap();
        let source = checkout.join(SKILL_FILE_NAME);
        fs::write(&source, "newer edits").unwrap();
        assert!(refuse_linked_target(&plain.join(SKILL_FILE_NAME)).is_ok());

        std::os::unix::fs::symlink(&source, plain.join(SKILL_FILE_NAME)).unwrap();
        std::os::unix::fs::symlink(&checkout, dir.join("linked")).unwrap();
        for target in [plain, dir.join("linked")] {
            let error = refuse_linked_target(&target.join(SKILL_FILE_NAME)).unwrap_err();
            assert_eq!(error.code, "INVALID_ARGUMENT");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn utc_timestamp_has_14_digits() {
        let ts = utc_timestamp_compact();
        assert_eq!(ts.len(), 14);
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
    }
}
