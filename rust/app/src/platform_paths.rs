//! OS-specific Ableton and agent-skill paths, as in `platform_paths.py` and `platform_detection.py`.

use std::path::PathBuf;

use crate::errors::{AppError, ExitCode, Stop};
use crate::pystr;

const CLAUDE_HOME_DIR_NAME: &str = ".claude";
const CURSOR_HOME_DIR_NAME: &str = ".cursor";

#[derive(Clone, Debug)]
pub struct PlatformPaths {
    home: PathBuf,
    remote_script_relative_dirs: &'static [&'static [&'static str]],
}

impl PlatformPaths {
    pub fn for_current_os() -> Result<Self, Stop> {
        let home = current_home()?;
        if cfg!(target_os = "macos") {
            Ok(Self {
                home,
                remote_script_relative_dirs: &[
                    &["Music", "Ableton", "User Library", "Remote Scripts"],
                    &["Documents", "Ableton", "User Library", "Remote Scripts"],
                ],
            })
        } else if cfg!(target_os = "linux") {
            Ok(Self {
                home,
                remote_script_relative_dirs: &[&["Ableton", "User Library", "Remote Scripts"]],
            })
        } else if cfg!(target_os = "windows") {
            Ok(Self {
                home,
                remote_script_relative_dirs: &[&[
                    "Documents",
                    "Ableton",
                    "User Library",
                    "Remote Scripts",
                ]],
            })
        } else {
            Err(AppError::with_code(
                "UNSUPPORTED_OS",
                format!("Unsupported operating system: {}", std::env::consts::OS),
                Some("Use Windows, macOS, or Linux.".to_string()),
                ExitCode::ExecutionFailed,
                None,
            )
            .into())
        }
    }

    pub fn remote_script_candidate_dirs(&self) -> Vec<PathBuf> {
        self.remote_script_relative_dirs
            .iter()
            .map(|parts| {
                let mut dir = self.home.clone();
                for part in *parts {
                    dir.push(part);
                }
                dir
            })
            .collect()
    }

    pub fn claude_home_dir(&self) -> PathBuf {
        self.home.join(CLAUDE_HOME_DIR_NAME)
    }

    pub fn cursor_home_dir(&self) -> PathBuf {
        self.home.join(CURSOR_HOME_DIR_NAME)
    }
}

fn current_home() -> Result<PathBuf, Stop> {
    if cfg!(windows) {
        return Err(Stop::Fallback);
    }
    let home = std::env::var_os("HOME")
        .and_then(|v| v.into_string().ok())
        .filter(|s| !s.is_empty())
        .ok_or(Stop::Fallback)?;
    Ok(PathBuf::from(pystr::path_str(&home)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_candidate_dirs_match_python_order() {
        let paths = PlatformPaths {
            home: PathBuf::from("/tmp/test-home"),
            remote_script_relative_dirs: &[
                &["Music", "Ableton", "User Library", "Remote Scripts"],
                &["Documents", "Ableton", "User Library", "Remote Scripts"],
            ],
        };
        let dirs: Vec<String> = paths
            .remote_script_candidate_dirs()
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            dirs,
            [
                "/tmp/test-home/Music/Ableton/User Library/Remote Scripts",
                "/tmp/test-home/Documents/Ableton/User Library/Remote Scripts",
            ]
        );
        assert_eq!(
            paths.claude_home_dir().to_string_lossy(),
            "/tmp/test-home/.claude"
        );
        assert_eq!(
            paths.cursor_home_dir().to_string_lossy(),
            "/tmp/test-home/.cursor"
        );
    }
}
