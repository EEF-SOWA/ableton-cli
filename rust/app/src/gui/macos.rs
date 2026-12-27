//! Isolated macOS FFI (`CoreGraphics`, `CoreFoundation`, `ApplicationServices`)
//! and timeout-guarded subprocess execution for `osascript`, `screencapture`, `agent-desktop`, `open`.

use std::io::{self, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::errors::{AppError, ExitCode};
use crate::pystr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub owner: String,
    pub title: String,
    pub number: i64,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    /// False for fully transparent windows and system layers (Dock, notifications, pointer).
    pub takes_clicks: bool,
}

#[derive(Debug)]
pub struct CmdOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug)]
pub enum CmdError {
    Timeout(Duration),
    Io(io::Error),
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(d) => write!(f, "timed out after {} seconds", d.as_secs()),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

#[derive(Debug)]
pub enum OsaError {
    Failed(String),
    NotFound(String),
    Timeout(Duration),
}

impl OsaError {
    pub fn is_assistive_denied(&self) -> bool {
        match self {
            Self::Failed(msg) => msg.contains("assistive access"),
            Self::NotFound(_) | Self::Timeout(_) => false,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Failed(msg) => msg.clone(),
            Self::NotFound(program) => format!("{} was not found", pystr::repr_str(program)),
            Self::Timeout(duration) => {
                format!("osascript timed out after {}s", duration.as_secs())
            }
        }
    }
}

pub const fn is_macos() -> bool {
    cfg!(target_os = "macos")
}

/// Runs `program` with `args` and kills the child if it exceeds `timeout`.
/// Drains stdout/stderr on background threads to prevent pipe-buffer deadlocks.
pub fn run_command_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<CmdOutput, CmdError> {
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(CmdError::Io)?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(CmdError::Timeout(timeout));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(CmdError::Io(err));
            }
        }
    };

    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();

    Ok(CmdOutput {
        status,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
    })
}

/// Format a Python-compatible `CalledProcessError` / `TimeoutExpired` message.
pub fn format_subprocess_error(program: &str, args: &[&str], err: &CmdError) -> String {
    let mut cmd_list = Vec::with_capacity(args.len() + 1);
    cmd_list.push(pystr::repr_str(program));
    for arg in args {
        cmd_list.push(pystr::repr_str(arg));
    }
    let cmd_repr = format!("[{}]", cmd_list.join(", "));
    match err {
        CmdError::Timeout(d) => {
            format!(
                "Command '{cmd_repr}' timed out after {} seconds",
                d.as_secs()
            )
        }
        CmdError::Io(io_err) => format!("{io_err}"),
    }
}

pub fn format_non_zero_exit(program: &str, args: &[&str], status: ExitStatus) -> String {
    let mut cmd_list = Vec::with_capacity(args.len() + 1);
    cmd_list.push(pystr::repr_str(program));
    for arg in args {
        cmd_list.push(pystr::repr_str(arg));
    }
    let cmd_repr = format!("[{}]", cmd_list.join(", "));
    let code = status.code().unwrap_or(-1);
    format!("Command '{cmd_repr}' returned non-zero exit status {code}.")
}

fn non_zero_exit_with_stderr(program: &str, args: &[&str], out: &CmdOutput) -> String {
    let detail = format_non_zero_exit(program, args, out.status);
    match out.stderr.trim() {
        "" => detail,
        stderr => format!("{detail} {stderr}"),
    }
}

/// Run `osascript -e <script>` with timeout.
pub fn osascript(script: &str, timeout: Duration) -> Result<String, OsaError> {
    osascript_args(&["-e", script], timeout)
}

/// Run `osascript` with custom argument slice and timeout.
pub fn osascript_args(args: &[&str], timeout: Duration) -> Result<String, OsaError> {
    let out = match run_command_timeout("osascript", args, timeout) {
        Ok(out) => out,
        Err(CmdError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
            return Err(OsaError::NotFound("osascript".to_string()));
        }
        Err(CmdError::Io(err)) => return Err(OsaError::Failed(err.to_string())),
        Err(CmdError::Timeout(d)) => return Err(OsaError::Timeout(d)),
    };
    if !out.status.success() {
        let msg = out.stderr.trim();
        return Err(OsaError::Failed(if msg.is_empty() {
            "osascript failed".to_string()
        } else {
            msg.to_string()
        }));
    }
    Ok(out.stdout)
}

/// Run `agent-desktop <args...>` and return its `data` field, matching `_agent_desktop` in `live_dialog.py`.
pub fn agent_desktop(args: &[&str]) -> Result<Value, String> {
    let out = run_command_timeout("agent-desktop", args, Duration::from_secs(30))
        .map_err(|err| err.to_string())?;
    let envelope: Value = serde_json::from_str(&out.stdout).map_err(|_| {
        let err = out.stderr.trim();
        if err.is_empty() {
            "agent-desktop printed no JSON".to_string()
        } else {
            err.to_string()
        }
    })?;
    if !envelope.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        let failure = envelope.get("error").and_then(Value::as_object);
        let code = failure
            .and_then(|e| e.get("code"))
            .map(py_str_opt)
            .unwrap_or_else(|| "None".to_string());
        let message = failure
            .and_then(|e| e.get("message"))
            .map(py_str_opt)
            .unwrap_or_else(|| "None".to_string());
        return Err(format!("{code}: {message}"));
    }
    envelope
        .get("data")
        .cloned()
        .ok_or_else(|| "agent-desktop envelope missing data".to_string())
}

fn py_str_opt(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        other => other.to_string(),
    }
}

/// Run `open -a <app>` (used by `plugin_window.rs`).
pub fn open_app(app: &str) -> Result<(), AppError> {
    let args = ["-a", app];
    match run_command_timeout("open", &args, Duration::from_secs(15)) {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let detail = format_non_zero_exit("open", &args, out.status);
            Err(AppError::with_code(
                "INTERNAL_ERROR",
                format!(
                    "could not bring {} to the front: {detail}",
                    pystr::repr_str(app)
                ),
                Some(
                    "Check the app name with --app, for example 'Ableton Live 12 Suite'."
                        .to_string(),
                ),
                ExitCode::ExecutionFailed,
                None,
            ))
        }
        Err(err) => {
            let detail = format_subprocess_error("open", &args, &err);
            Err(AppError::with_code(
                "INTERNAL_ERROR",
                format!(
                    "could not bring {} to the front: {detail}",
                    pystr::repr_str(app)
                ),
                Some(
                    "Check the app name with --app, for example 'Ableton Live 12 Suite'."
                        .to_string(),
                ),
                ExitCode::ExecutionFailed,
                None,
            ))
        }
    }
}

/// Run a command that must exit 0 within 15 seconds; a failure carries its stderr.
pub fn run_checked(program: &str, args: &[&str]) -> Result<(), AppError> {
    let detail = match run_command_timeout(program, args, Duration::from_secs(15)) {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => non_zero_exit_with_stderr(program, args, &out),
        Err(err) => format_subprocess_error(program, args, &err),
    };
    Err(AppError::with_code(
        "INTERNAL_ERROR",
        format!("command {} failed: {detail}", pystr::repr_str(program)),
        Some("Check that Live is installed and the app name matches --live-app.".to_string()),
        ExitCode::ExecutionFailed,
        None,
    ))
}

#[cfg(target_os = "macos")]
mod darwin {
    use std::ffi::{CStr, CString, c_char, c_double, c_long, c_void};
    use std::ptr;
    use std::thread;
    use std::time::Duration;

    use super::WindowInfo;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_FLOAT64_TYPE: isize = 6;
    const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1;
    const K_CG_NULL_WINDOW_ID: u32 = 0;
    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
    const K_CG_DOCK_WINDOW_LEVEL: i64 = 20;
    const SHIFT_FLAG: u64 = 0x2_0000;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFArrayGetCount(the_array: *const c_void) -> c_long;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: c_long) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: c_long,
            encoding: u32,
        ) -> bool;
        fn CFNumberGetValue(number: *const c_void, the_type: isize, value_ptr: *mut c_void)
        -> bool;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateMouseEvent(
            source: *const c_void,
            mouse_type: u32,
            mouse_cursor_position: CGPoint,
            mouse_button: u32,
        ) -> *const c_void;
        fn CGEventSetFlags(event: *const c_void, flags: u64);
        fn CGEventPost(tap: u32, event: *const c_void);
    }

    /// RAII guard that calls `CFRelease` on non-null CoreFoundation / CGEvent references on drop.
    struct CfGuard(*const c_void);

    impl CfGuard {
        fn new(ptr: *const c_void) -> Option<Self> {
            if ptr.is_null() { None } else { Some(Self(ptr)) }
        }

        fn as_ptr(&self) -> *const c_void {
            self.0
        }
    }

    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation / CGEvent reference created via
                // `CGWindowListCopyWindowInfo`, `CFStringCreateWithCString`, or `CGEventCreate*`.
                unsafe {
                    CFRelease(self.0);
                }
            }
        }
    }

    fn dict_value(dict: *const c_void, key: &str) -> *const c_void {
        let Ok(c_key) = CString::new(key) else {
            return ptr::null();
        };
        // SAFETY: `c_key` is a valid NUL-terminated C string.
        let cf_key_raw = unsafe {
            CFStringCreateWithCString(ptr::null(), c_key.as_ptr(), K_CF_STRING_ENCODING_UTF8)
        };
        let Some(cf_key) = CfGuard::new(cf_key_raw) else {
            return ptr::null();
        };
        // SAFETY: `dict` is a valid CFDictionaryRef borrowed from the window list array,
        // and `cf_key` is a valid CFStringRef released when `cf_key` drops.
        unsafe { CFDictionaryGetValue(dict, cf_key.as_ptr()) }
    }

    fn cf_string(value: *const c_void) -> String {
        if value.is_null() {
            return String::new();
        }
        let mut buf = [0 as c_char; 4096];
        // SAFETY: `value` is a borrowed CFStringRef from CFDictionaryGetValue, `buf` is 4096 bytes.
        let ok = unsafe {
            CFStringGetCString(
                value,
                buf.as_mut_ptr(),
                buf.len() as c_long,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if !ok {
            return String::new();
        }
        // SAFETY: `CFStringGetCString` NUL-terminates `buf` on success.
        let cstr = unsafe { CStr::from_ptr(buf.as_ptr()) };
        cstr.to_string_lossy().into_owned()
    }

    fn cf_float(value: *const c_void) -> f64 {
        if value.is_null() {
            return 0.0;
        }
        let mut out: c_double = 0.0;
        // SAFETY: `value` is a borrowed CFNumberRef and `out` is a writable `f64`.
        let ok = unsafe {
            CFNumberGetValue(
                value,
                K_CF_NUMBER_FLOAT64_TYPE,
                (&raw mut out).cast::<c_void>(),
            )
        };
        if ok { out } else { 0.0 }
    }

    fn cf_number(value: *const c_void) -> i64 {
        cf_float(value) as i64
    }

    /// The Dock and Notification Center own windows as large as the screen that pass clicks on.
    /// shortcut: an open pop-up menu (layer 101) is missed too, add its layer if clicks hit one.
    pub(super) fn takes_clicks(alpha: f64, layer: i64) -> bool {
        alpha > 0.0 && layer < K_CG_DOCK_WINDOW_LEVEL
    }

    pub fn list_onscreen_windows() -> Vec<WindowInfo> {
        // SAFETY: Valid CoreGraphics window list flags; returns an owned CFArrayRef or null.
        let array_raw = unsafe {
            CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY, K_CG_NULL_WINDOW_ID)
        };
        let Some(array) = CfGuard::new(array_raw) else {
            return Vec::new();
        };

        // SAFETY: `array` is a valid CFArrayRef held by the RAII guard.
        let count = unsafe { CFArrayGetCount(array.as_ptr()) };
        let mut windows = Vec::with_capacity(usize::try_from(count).unwrap_or(0));

        for index in 0..count {
            // SAFETY: `index` is within `0..count` for `array`.
            let info = unsafe { CFArrayGetValueAtIndex(array.as_ptr(), index) };
            if info.is_null() {
                continue;
            }
            let bounds = dict_value(info, "kCGWindowBounds");
            if bounds.is_null() {
                continue;
            }
            windows.push(WindowInfo {
                owner: cf_string(dict_value(info, "kCGWindowOwnerName")),
                title: cf_string(dict_value(info, "kCGWindowName")),
                number: cf_number(dict_value(info, "kCGWindowNumber")),
                x: cf_number(dict_value(bounds, "X")),
                y: cf_number(dict_value(bounds, "Y")),
                width: cf_number(dict_value(bounds, "Width")),
                height: cf_number(dict_value(bounds, "Height")),
                takes_clicks: takes_clicks(
                    cf_float(dict_value(info, "kCGWindowAlpha")),
                    cf_number(dict_value(info, "kCGWindowLayer")),
                ),
            });
        }
        windows
    }

    pub fn post_click((x, y): (f64, f64), shift: bool) {
        let flags = if shift { SHIFT_FLAG } else { 0 };
        for kind in [K_CG_EVENT_LEFT_MOUSE_DOWN, K_CG_EVENT_LEFT_MOUSE_UP] {
            // SAFETY: Valid mouse event parameters; returned event is managed by `CfGuard`.
            let event_raw =
                unsafe { CGEventCreateMouseEvent(ptr::null(), kind, CGPoint { x, y }, 0) };
            if let Some(event) = CfGuard::new(event_raw) {
                // SAFETY: `event` is a valid CGEventRef.
                unsafe {
                    CGEventSetFlags(event.as_ptr(), flags);
                    CGEventPost(K_CG_HID_EVENT_TAP, event.as_ptr());
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(not(target_os = "macos"))]
mod darwin {
    use super::WindowInfo;

    pub fn list_onscreen_windows() -> Vec<WindowInfo> {
        Vec::new()
    }

    pub fn post_click(_point: (f64, f64), _shift: bool) {}
}

pub fn list_onscreen_windows() -> Vec<WindowInfo> {
    darwin::list_onscreen_windows()
}

pub fn post_click(point: (f64, f64), shift: bool) {
    darwin::post_click(point, shift);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn full_screen_system_layers_do_not_take_clicks() {
        // Normal, floating plug-in and modal windows.
        for layer in [0, 3, 8] {
            assert!(darwin::takes_clicks(1.0, layer));
        }
        // Dock, Notification Center and pointer.
        for layer in [20, 23, 2_147_483_630] {
            assert!(!darwin::takes_clicks(1.0, layer));
        }
        assert!(!darwin::takes_clicks(0.0, 0));
    }

    #[test]
    fn timeout_runner_kills_long_running_command() {
        let err = run_command_timeout("sleep", &["5"], Duration::from_millis(50)).unwrap_err();
        assert!(matches!(err, CmdError::Timeout(_)));
    }

    #[test]
    fn a_failed_command_reports_its_stderr() {
        assert!(run_checked("sh", &["-c", "exit 0"]).is_ok());
        let error = run_checked("sh", &["-c", "echo no such app >&2; exit 1"]).unwrap_err();
        assert_eq!(error.code, "INTERNAL_ERROR");
        assert_eq!(error.exit_code, ExitCode::ExecutionFailed);
        assert!(
            error
                .message
                .ends_with("non-zero exit status 1. no such app"),
            "{}",
            error.message
        );
        let missing = run_checked("ableton-cli-no-such-program", &[]).unwrap_err();
        assert_eq!(missing.exit_code, ExitCode::ExecutionFailed);
    }

    #[test]
    fn timeout_runner_captures_stdout_and_stderr() {
        let out = run_command_timeout(
            "sh",
            &["-c", "echo hi; echo err >&2"],
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout.trim(), "hi");
        assert_eq!(out.stderr.trim(), "err");
    }
}
