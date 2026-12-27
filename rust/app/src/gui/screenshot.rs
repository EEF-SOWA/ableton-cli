//! Capture the screen or a window as a PNG via `/usr/sbin/screencapture` (macOS only),
//! mirroring `src/ableton_cli/screenshot.py`.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::macos::{self, CmdError, WindowInfo};
use crate::gui::{expanduser, unsupported_os_error};
use crate::output;
use crate::pystr::{self, IntParse};

const SCREEN_RECORDING_HINT: &str = "Grant Screen Recording permission to the terminal running \
ableton-cli in System Settings > Privacy & Security > Screen Recording.";

fn invalid_argument(message: impl Into<String>, hint: &str) -> AppError {
    AppError::invalid_argument(message, hint)
}

fn utc_stamp_ymd_hms() -> String {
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

    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

pub fn default_screenshot_path() -> PathBuf {
    std::env::temp_dir().join(format!("ableton-live-{}.png", utc_stamp_ymd_hms()))
}

pub fn find_window<'a>(windows: &'a [WindowInfo], query: &str) -> Result<&'a WindowInfo, Stop> {
    let needle = pystr::casefold(query);
    let mut best: Option<&WindowInfo> = None;
    let mut best_area: i64 = -1;

    for w in windows {
        if pystr::casefold(&w.title).contains(&needle)
            || pystr::casefold(&w.owner).contains(&needle)
        {
            let area = w.width.saturating_mul(w.height);
            // Strictly greater preserves Python's `max()` tie-breaking (first maximum).
            if best.is_none() || area > best_area {
                best = Some(w);
                best_area = area;
            }
        }
    }

    best.ok_or_else(|| {
        invalid_argument(
            format!("no on-screen window matches {}", pystr::repr_str(query)),
            "Open the plug-in window in Live with the wrench icon in the device title bar, \
             then retry. Screen Recording permission is needed to read window titles.",
        )
        .into()
    })
}

pub fn validate_region(region: &str) -> Result<String, Stop> {
    let parts: Vec<&str> = region.split(',').map(pystr::strip).collect();
    if parts.len() != 4 {
        return Err(invalid_argument(
            format!(
                "region must be four integers x,y,w,h, got {}",
                pystr::repr_str(region)
            ),
            "Pass a region such as '0,0,1440,900'.",
        )
        .into());
    }
    let mut values = Vec::with_capacity(4);
    for part in parts {
        match pystr::parse_int(part) {
            IntParse::Value(v) => values.push(v),
            IntParse::Invalid => {
                return Err(invalid_argument(
                    format!(
                        "region must contain integers, got {}",
                        pystr::repr_str(region)
                    ),
                    "Pass a region such as '0,0,1440,900'.",
                )
                .into());
            }
            IntParse::Unsupported => return Err(Stop::Fallback),
        }
    }
    if values[2] <= 0 || values[3] <= 0 {
        return Err(invalid_argument(
            format!(
                "region width and height must be positive, got {}",
                pystr::repr_str(region)
            ),
            "Pass a region such as '0,0,1440,900'.",
        )
        .into());
    }
    Ok(values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(","))
}

pub fn normalize_target_path(raw_path: Option<&str>) -> Result<PathBuf, Stop> {
    let mut target = match raw_path {
        Some(raw) => expanduser(&pystr::path_str(raw))?,
        None => default_screenshot_path(),
    };
    let is_png = target
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !is_png {
        if target.file_name().is_none() {
            // Python `Path(".").with_suffix(".png")` raises ValueError (exit 99).
            return Err(Stop::Fallback);
        }
        target.set_extension("png");
    }
    Ok(target)
}

pub fn capture_screenshot(
    path: Option<&str>,
    region: Option<&str>,
    window: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let target = normalize_target_path(path)?;
    if region.is_some() && window.is_some() {
        return Err(invalid_argument(
            "pass either region or window, not both",
            "Use --region for a screen rectangle or --window for a window title.",
        )
        .into());
    }
    let validated_region = match region {
        Some(r) => Some(validate_region(r)?),
        None => None,
    };

    if !macos::is_macos() {
        return Err(unsupported_os_error(
            format!(
                "screenshot capture is not implemented on {}",
                std::env::consts::OS
            ),
            "Run the command on macOS, or capture the screen with the system tool.",
        )
        .into());
    }

    let mut window_title: Option<String> = None;
    let mut window_number: i64 = 0;
    if let Some(query) = window {
        let windows = macos::list_onscreen_windows();
        let found = find_window(&windows, query)?;
        if found.number == 0 {
            return Err(invalid_argument(
                format!("could not read a window id for {}", pystr::repr_str(query)),
                "Grant Screen Recording permission, then retry the capture.",
            )
            .into());
        }
        window_number = found.number;
        window_title = Some(if !found.title.is_empty() {
            found.title.clone()
        } else {
            found.owner.clone()
        });
    }

    let target_str = target.to_string_lossy().into_owned();
    let window_num_str = window_number.to_string();
    let mut args: Vec<&str> = vec!["-x"];
    if window_number != 0 {
        args.extend(["-l", &window_num_str, "-o"]);
    } else if let Some(ref reg) = validated_region {
        args.extend(["-R", reg.as_str()]);
    }
    args.push(&target_str);

    let completed =
        match macos::run_command_timeout("screencapture", &args, Duration::from_secs(30)) {
            Ok(out) => out,
            Err(CmdError::Timeout(_)) => {
                return Err(AppError::timeout(
                    "screencapture did not finish within 30 seconds",
                    "Retry the capture, or close the screen-sharing session that may block it.",
                )
                .into());
            }
            Err(CmdError::Io(err)) => {
                return Err(AppError::with_code(
                    "INTERNAL_ERROR",
                    format!("could not run screencapture: {err}"),
                    Some("Verify that /usr/sbin/screencapture exists on this machine.".to_string()),
                    ExitCode::ExecutionFailed,
                    None,
                )
                .into());
            }
        };

    if !completed.status.success() {
        let raw_detail = if !completed.stderr.is_empty() {
            &completed.stderr
        } else {
            &completed.stdout
        };
        let detail = pystr::strip(raw_detail).to_string();
        let code = completed.status.code().unwrap_or(-1);
        let details = output::object(json!({
            "path": target_str,
            "stderr": detail,
        }));
        return Err(AppError::with_code(
            "INTERNAL_ERROR",
            format!("screencapture failed with exit code {code}: {detail}"),
            Some(SCREEN_RECORDING_HINT.to_string()),
            ExitCode::ExecutionFailed,
            Some(details),
        )
        .into());
    }

    let size = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        let details = output::object(json!({ "path": target_str }));
        return Err(AppError::with_code(
            "INTERNAL_ERROR",
            format!("screencapture produced no image at {}", target.display()),
            Some(SCREEN_RECORDING_HINT.to_string()),
            ExitCode::ExecutionFailed,
            Some(details),
        )
        .into());
    }

    Ok(output::object(json!({
        "path": target_str,
        "bytes": size,
        "region": validated_region,
        "window": window_title,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_region_parses_and_rejects_bad_inputs() {
        assert_eq!(
            validate_region("0, 0, 1440, 900").ok().as_deref(),
            Some("0,0,1440,900")
        );
        assert_eq!(
            validate_region("-10, 20, 800, 600").ok().as_deref(),
            Some("-10,20,800,600")
        );
        for bad in ["0,0,0,900", "0,0,100,-5", "1,2,3", "a,b,c,d", "héllo wörld"] {
            assert!(matches!(validate_region(bad), Err(Stop::Error(_))), "{bad}");
        }
    }

    #[test]
    fn find_window_prefers_largest_and_first_tie() {
        let windows = vec![
            WindowInfo {
                owner: "Live".to_string(),
                title: "Set".to_string(),
                number: 101,
                x: 0,
                y: 38,
                width: 1800,
                height: 1072,
                takes_clicks: true,
            },
            WindowInfo {
                owner: "Live".to_string(),
                title: "Silk".to_string(),
                number: 202,
                x: 1000,
                y: 200,
                width: 600,
                height: 500,
                takes_clicks: true,
            },
        ];
        assert_eq!(find_window(&windows, "silk").ok().unwrap().number, 202);
        assert_eq!(find_window(&windows, "live").ok().unwrap().number, 101);
        assert!(matches!(
            find_window(&windows, "Serum"),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT"
        ));
    }

    #[test]
    fn normalize_target_path_adds_png_suffix_like_pathlib() {
        assert_eq!(
            normalize_target_path(Some("shot")).ok().unwrap(),
            PathBuf::from("shot.png")
        );
        assert_eq!(
            normalize_target_path(Some("shot.PNG")).ok().unwrap(),
            PathBuf::from("shot.PNG")
        );
        assert_eq!(
            normalize_target_path(Some("shot.jpg")).ok().unwrap(),
            PathBuf::from("shot.png")
        );
        assert!(matches!(
            normalize_target_path(Some("")),
            Err(Stop::Fallback)
        ));
    }
}
