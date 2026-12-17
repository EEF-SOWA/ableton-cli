//! macOS GUI automation modules (Wave 6), mirroring `live_dialog.py`, `live_menu.py`,
//! `live_set.py`, `live_restart.py`, `plugin_window.py`, and `screenshot.py`.

pub mod live_ax;
pub mod live_dialog;
pub mod live_menu;
pub mod live_restart;
pub mod live_set;
pub mod macos;
pub mod plugin_window;
pub mod screenshot;

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::errors::{AppError, ExitCode, Stop};
use crate::pystr;

/// Format a slice of strings like Python's `str(list[str])` (`['a', 'b']`).
pub fn py_repr_str_list(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|s| pystr::repr_str(s)).collect();
    format!("[{}]", inner.join(", "))
}

/// Expand leading `~` or `~/...` using `HOME`, matching `Path.expanduser()` on POSIX.
pub fn expanduser(raw: &str) -> Result<PathBuf, Stop> {
    if raw == "~" {
        let home = env::var_os("HOME")
            .and_then(|v| v.into_string().ok())
            .filter(|s| !s.is_empty())
            .ok_or(Stop::Fallback)?;
        return Ok(PathBuf::from(home));
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        let home = env::var_os("HOME")
            .and_then(|v| v.into_string().ok())
            .filter(|s| !s.is_empty())
            .ok_or(Stop::Fallback)?;
        let rest_trimmed = rest.trim_start_matches('/');
        if rest_trimmed.is_empty() {
            return Ok(PathBuf::from(home));
        }
        return Ok(PathBuf::from(home).join(rest_trimmed));
    }
    if raw.starts_with('~') {
        // `~otheruser`: defer to Python pwd lookup.
        return Err(Stop::Fallback);
    }
    Ok(PathBuf::from(raw))
}

/// Non-strict `Path.resolve()` matching Python `pathlib.Path.resolve(strict=False)` on POSIX:
/// canonicalizes the longest existing prefix (resolving `/tmp` -> `/private/tmp`, symlinks, etc.)
/// and resolves `.` / `..` lexically on the remaining non-existent tail.
pub fn resolve_non_strict(path: &Path) -> Result<PathBuf, Stop> {
    let abs = if path.is_relative() {
        env::current_dir().map_err(|_| Stop::Fallback)?.join(path)
    } else {
        path.to_path_buf()
    };

    let mut resolved = PathBuf::from("/");
    let mut in_missing_tail = false;

    for comp in abs.components() {
        match comp {
            Component::RootDir => {
                resolved = PathBuf::from("/");
                in_missing_tail = false;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !in_missing_tail && let Ok(canon) = fs::canonicalize(&resolved) {
                    resolved = canon;
                }
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if !in_missing_tail {
                    match fs::canonicalize(&resolved) {
                        Ok(canon) => resolved = canon,
                        Err(err)
                            if err.kind() == ErrorKind::NotFound
                                || err.raw_os_error() == Some(20) =>
                        {
                            in_missing_tail = true;
                        }
                        Err(_) => return Err(Stop::Fallback),
                    }
                }
            }
            Component::Prefix(_) => return Err(Stop::Fallback),
        }
    }
    Ok(resolved)
}

/// Hangul Jamo NFD -> NFC composition, plus combining-mark guard for non-ASCII text.
/// Returns `Err(Stop::Fallback)` if non-Hangul combining marks are present so Python's
/// `unicodedata.normalize("NFC", ...)` remains exact for arbitrary Unicode.
pub fn nfc_normalize(text: &str) -> Result<String, Stop> {
    if text.is_ascii() {
        return Ok(text.to_string());
    }

    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let code = ch as u32;

        // Hangul Leading Jamo U+1100..=U+1112
        if (0x1100..=0x1112).contains(&code)
            && i + 1 < chars.len()
            && (0x1161..=0x1175).contains(&(chars[i + 1] as u32))
        {
            let l_index = code - 0x1100;
            let v_index = (chars[i + 1] as u32) - 0x1161;
            let mut t_index = 0_u32;
            let mut advance = 2;
            if i + 2 < chars.len() {
                let t_code = chars[i + 2] as u32;
                if (0x11A8..=0x11C2).contains(&t_code) {
                    t_index = t_code - 0x11A7;
                    advance = 3;
                }
            }
            let syllable = 0xAC00 + (l_index * 21 + v_index) * 28 + t_index;
            if let Some(composed) = char::from_u32(syllable) {
                out.push(composed);
                i += advance;
                continue;
            }
        }

        // Non-Hangul combining marks or Hangul Jamo blocks outside standard L/V/T:
        // defer to Python's unicodedata.normalize("NFC", ...).
        if matches!(
            code,
            0x0300..=0x036F
                | 0x1100..=0x11FF
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x20D0..=0x20FF
                | 0xA960..=0xA97F
                | 0xD7B0..=0xD7FF
                | 0xFE20..=0xFE2F
        ) {
            return Err(Stop::Fallback);
        }

        out.push(ch);
        i += 1;
    }

    Ok(out)
}

pub fn unsupported_os_error(message: impl Into<String>, hint: &str) -> AppError {
    AppError::with_code(
        "UNSUPPORTED_OS",
        message,
        Some(hint.to_string()),
        ExitCode::ExecutionFailed,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nfc_normalizes_decomposed_hangul() {
        // NFD for "가나다"
        let nfd = "\u{1100}\u{1161}\u{1102}\u{1161}\u{1103}\u{1161}";
        assert_eq!(nfc_normalize(nfd).ok().as_deref(), Some("가나다"));
        // NFD for "한글" (with trailing consonants)
        let nfd2 = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}";
        assert_eq!(nfc_normalize(nfd2).ok().as_deref(), Some("한글"));
        // Precomposed UTF-8 passes through
        assert_eq!(
            nfc_normalize("héllo wörld").ok().as_deref(),
            Some("héllo wörld")
        );
        // Combining Latin accent defers to Python
        assert!(matches!(nfc_normalize("e\u{0301}"), Err(Stop::Fallback)));
    }

    #[test]
    fn py_repr_str_list_matches_python() {
        let items = vec!["Yes".to_string(), "Don't Save".to_string()];
        assert_eq!(py_repr_str_list(&items), "['Yes', \"Don't Save\"]");
    }
}
