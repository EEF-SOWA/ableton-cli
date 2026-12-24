//! Remote Script and agent-skill installers, as in `src/ableton_cli/installer.py`.

use std::fs;
use std::io;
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

fn write_bundled_remote_script(target: &Path) -> io::Result<()> {
    fs::create_dir_all(target)?;
    for (rel_path, bytes) in assets::remote_script_files() {
        let dest = target.join(rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, bytes)?;
    }
    Ok(())
}

/// Whether anything is at `path`, a dangling symlink included.
fn occupied(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn new_backup_path(target_root: &Path, timestamp: &str) -> PathBuf {
    let base = target_root
        .parent()
        .unwrap_or(Path::new("/"))
        .join(REMOTE_SCRIPT_BACKUP_DIR_NAME);
    let name = format!("{REMOTE_SCRIPT_DIR_NAME}.backup-{timestamp}");
    let mut path = base.join(&name);
    let mut suffix = 0;
    while occupied(&path) {
        suffix += 1;
        path = base.join(format!("{name}-{suffix}"));
    }
    path
}

/// Moves the installed script to `backup` and writes the new one with `write`; on failure the
/// previous script is put back, so Live keeps a working one.
fn replace_remote_script(
    target: &Path,
    backup: Option<&Path>,
    write: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Some(backup) = backup {
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(target, backup)?;
    }
    let installed = write(target).and_then(|()| {
        // The bundled script has no config, so an update would reset the port and token.
        match backup.map(|dir| dir.join(REMOTE_SCRIPT_CONFIG_FILENAME)) {
            Some(config) if config.exists() => {
                fs::copy(config, target.join(REMOTE_SCRIPT_CONFIG_FILENAME)).map(|_| ())
            }
            _ => Ok(()),
        }
    });
    if installed.is_err() {
        // The write error is the one to report; `install_failed` names a backup left behind.
        let _ = fs::remove_dir_all(target);
        if let Some(backup) = backup {
            let _ = fs::rename(backup, target);
        }
    }
    installed
}

fn install_failed(target: &Path, backup: Option<&Path>, err: &io::Error) -> AppError {
    let mut details = output::object(json!({
        "target": target.to_string_lossy(),
        "error": err.to_string(),
    }));
    let mut hint = "Check the permissions and free space of the Remote Scripts folder, then retry."
        .to_string();
    // Only there when putting the previous script back failed as well.
    if let Some(backup) = backup.filter(|path| occupied(path)) {
        details.insert("backup".to_string(), json!(backup.to_string_lossy()));
        hint.push_str(&format!(
            " The previous Remote Script is in {}.",
            backup.display()
        ));
    }
    AppError::remote_script_not_installed(
        format!(
            "Remote Script could not be installed: {}: {err}",
            target.display()
        ),
        &hint,
        Some(details),
    )
}

pub fn install_remote_script(
    dry_run: bool,
    _yes: bool,
    platform_paths: &PlatformPaths,
) -> Result<Map<String, Value>, Stop> {
    if assets::remote_script_files().is_empty() {
        return Err(AppError::remote_script_not_installed(
            "Remote Script source not found: <bundled>",
            "Reinstall ableton-cli package including remote_script assets.",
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
        if occupied(&target) {
            action = "update";
            let bp = new_backup_path(&target_root, &utc_timestamp_compact());
            backups.push(bp.to_string_lossy().into_owned());
            backup_path = Some(bp);
        }

        if !dry_run {
            let backup = backup_path.as_deref();
            replace_remote_script(&target, backup, write_bundled_remote_script)
                .map_err(|err| install_failed(&target, backup, &err))?;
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

    /// An empty `Remote Scripts` folder in its own temp folder.
    fn target_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ableton-cli-install-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("Remote Scripts");
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn backups_in_the_same_second_get_their_own_path() {
        let root = target_root("collision");
        let first = new_backup_path(&root, "20260101000000");
        assert!(first.ends_with("Remote Script Backups/AbletonCliRemote.backup-20260101000000"));
        fs::create_dir_all(&first).unwrap();
        let second = new_backup_path(&root, "20260101000000");
        assert!(second.ends_with("AbletonCliRemote.backup-20260101000000-1"));
        // A dangling link takes the name too.
        std::os::unix::fs::symlink("missing", &second).unwrap();
        let third = new_backup_path(&root, "20260101000000");
        assert!(third.ends_with("AbletonCliRemote.backup-20260101000000-2"));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_failed_write_puts_the_previous_script_back() {
        let root = target_root("rollback");
        let target = root.join(REMOTE_SCRIPT_DIR_NAME);
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("old.py"), "old").unwrap();
        let backup = new_backup_path(&root, "20260101000000");
        let partial_write = |target: &Path| {
            fs::create_dir_all(target)?;
            fs::write(target.join("new.py"), "half")?;
            Err(io::Error::other("disk full"))
        };

        let err = replace_remote_script(&target, Some(&backup), partial_write).unwrap_err();
        assert_eq!(fs::read_to_string(target.join("old.py")).unwrap(), "old");
        assert!(!target.join("new.py").exists());
        assert!(!occupied(&backup));

        let error = install_failed(&target, Some(&backup), &err);
        assert_eq!(error.code, "REMOTE_SCRIPT_NOT_INSTALLED");
        assert_eq!(error.exit_code, ExitCode::RemoteScriptNotDetected);
        assert!(error.message.contains("disk full"), "{}", error.message);
        assert!(!error.details.unwrap().contains_key("backup"));

        // A first install leaves nothing behind.
        fs::remove_dir_all(&target).unwrap();
        assert!(replace_remote_script(&target, None, partial_write).is_err());
        assert!(!occupied(&target));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_dangling_link_is_backed_up_and_replaced_and_the_config_is_carried() {
        let root = target_root("dangling");
        let target = root.join(REMOTE_SCRIPT_DIR_NAME);
        std::os::unix::fs::symlink(root.join("gone"), &target).unwrap();
        assert!(!target.exists() && occupied(&target));
        let backup = new_backup_path(&root, "20260101000000");
        replace_remote_script(&target, Some(&backup), write_bundled_remote_script).unwrap();
        assert!(backup.is_symlink());
        assert!(!target.is_symlink());
        assert!(target.join("__init__.py").is_file());

        fs::write(target.join(REMOTE_SCRIPT_CONFIG_FILENAME), "{}").unwrap();
        let backup = new_backup_path(&root, "20260101000000");
        replace_remote_script(&target, Some(&backup), write_bundled_remote_script).unwrap();
        assert!(target.join(REMOTE_SCRIPT_CONFIG_FILENAME).is_file());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn utc_timestamp_has_14_digits() {
        let ts = utc_timestamp_compact();
        assert_eq!(ts.len(), 14);
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
    }
}
