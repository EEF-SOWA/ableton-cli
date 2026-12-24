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
        let home = home_dir()?;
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

/// A non-empty UTF-8 environment variable.
pub fn env_text(name: &str) -> Option<String> {
    std::env::var_os(name)
        .and_then(|value| value.into_string().ok())
        .filter(|value| !value.is_empty())
}

/// `Path.home()`: `USERPROFILE`, then `HOMEDRIVE` + `HOMEPATH`, on Windows; `HOME` elsewhere.
pub fn home_dir() -> Result<PathBuf, Stop> {
    home_from(cfg!(windows), env_text)
}

pub fn home_from(windows: bool, var: impl Fn(&str) -> Option<String>) -> Result<PathBuf, Stop> {
    let home = if windows {
        var("USERPROFILE").or_else(|| {
            let path = var("HOMEPATH")?;
            Some(var("HOMEDRIVE").unwrap_or_default() + &path)
        })
    } else {
        var("HOME").map(|home| pystr::path_str(&home))
    };
    home.map(PathBuf::from).ok_or_else(|| {
        let name = if windows { "USERPROFILE" } else { "HOME" };
        AppError::config_invalid(
            "Could not determine the home directory".to_string(),
            &format!("Set {name} to your user folder."),
        )
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_comes_from_the_variables_of_each_os() {
        let home = |windows: bool, vars: &[(&str, &str)]| {
            home_from(windows, |name| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            })
        };
        let profile = [("USERPROFILE", r"C:\Users\me"), ("HOME", "/other")];
        assert_eq!(home(true, &profile).ok(), Some(r"C:\Users\me".into()));
        assert_eq!(home(false, &profile).ok(), Some("/other".into()));
        let drive = [("HOMEDRIVE", "D:"), ("HOMEPATH", r"\me")];
        assert_eq!(home(true, &drive).ok(), Some(r"D:\me".into()));
        for windows in [true, false] {
            assert!(matches!(
                home(windows, &[]),
                Err(Stop::Error(e)) if e.code == "CONFIG_INVALID"
            ));
        }
    }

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
