//! Whole-file replacement that never leaves a half-written file behind.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Writes `content` to a synced sibling temp file and renames it over `path`, creating missing
/// parents. A `private` file is only ever readable by its owner; otherwise the old mode is kept.
pub fn write(path: &Path, content: &[u8], private: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // A linked file (dotfiles repositories) is replaced where it lives; the link stays.
    let target = if path.is_symlink() {
        match fs::canonicalize(path) {
            // The link's file does not exist yet: create it where the link points.
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let linked = path.with_file_name(fs::read_link(path)?);
                return write(&linked, content, private);
            }
            resolved => resolved?,
        }
    } else {
        path.to_path_buf()
    };
    let temp = temp_sibling(&target);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let written = (|| {
        if !private && let Ok(old) = fs::metadata(&target) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(content)?;
        file.sync_all()?;
        fs::rename(&temp, &target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

fn temp_sibling(target: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn write_replaces_the_file_keeps_links_and_modes_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("ableton-cli-atomic-{}", std::process::id()));
        fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let real = dir.join("dotfiles/zshrc");
        let link = dir.join(".zshrc");
        fs::write(&real, "old").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&real, &link).unwrap();
        let mode = || fs::metadata(&real).unwrap().permissions().mode() & 0o777;

        write(&link, b"new", false).unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(mode(), 0o640);

        write(&link, b"secret", true).unwrap();
        assert_eq!(mode(), 0o600);
        assert_eq!(fs::read_dir(dir.join("dotfiles")).unwrap().count(), 1);

        // Renaming over a folder fails after the temp file was written.
        assert!(write(&dir.join("dotfiles"), b"x", false).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_creates_the_missing_target_of_a_dangling_link() {
        let dir = std::env::temp_dir().join(format!("ableton-cli-dangling-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let link = dir.join(".zshrc");
        let chained = dir.join("chained");
        symlink("dotfiles/zshrc", &link).unwrap();
        symlink(".zshrc", &chained).unwrap();

        write(&chained, b"new", false).unwrap();
        assert!(chained.is_symlink() && link.is_symlink());
        assert_eq!(
            fs::read_to_string(dir.join("dotfiles/zshrc")).unwrap(),
            "new"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
