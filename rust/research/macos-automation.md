# Research: macOS Automation (`-framework`, `osascript`, `screencapture`)

## Primary Sources Checked
- `src/ableton_cli/live_dialog.py:74-80` — `subprocess.run(["osascript", "-e", script], timeout=15)`
- `src/ableton_cli/live_menu.py:175` — `ctypes.cdll.LoadLibrary(ctypes.util.find_library("ApplicationServices"))` for `CGEventCreateMouseEvent` / `CGEventPost` / `CGEventSetFlags`
- `src/ableton_cli/live_restart.py:42` — `osascript`
- `src/ableton_cli/live_set.py:23,74-239` — `osascript` + `agent-desktop` subprocess
- `src/ableton_cli/plugin_window.py:40,130` — `ApplicationServices.framework` (`CGWindowListCopyWindowInfo` / `CGEvent*`) + `osascript`
- `src/ableton_cli/screenshot.py:52-100,194` — `CoreGraphics.framework` (`CGWindowListCopyWindowInfo`), `CoreFoundation.framework` (`CFArray*`, `CFDictionaryGetValue`, `CFString*`, `CFNumberGetValue`, `CFRelease`), and `/usr/sbin/screencapture -x`

## Recommendation
1. Subprocess calls (`osascript`, `screencapture`, `agent-desktop`): port directly using `std::process::Command` with timeout handling.
2. Framework calls (`CoreGraphics`, `CoreFoundation`, `ApplicationServices`): keep isolated in one `#[cfg(target_os = "macos")]` FFI module with `#[link(name = "CoreGraphics", kind = "framework")]` / `#[link(name = "CoreFoundation", kind = "framework")]` / `#[link(name = "ApplicationServices", kind = "framework")]`, or use `core-graphics` + `core-foundation` crates to avoid hand-writing CF memory management.
3. On non-macOS targets, compile-gate with `#[cfg(not(target_os = "macos"))]` returning `ErrorCode::UNSUPPORTED_OS` (matching Python behavior).

## Semantic Traps
- `CFRelease` must always be called on `CFArrayRef` and created `CFStringRef` keys (use RAII guard structs in Rust so early returns never leak).
- `osascript` timeout is 15s (`live_dialog.py:76`) and `screencapture` timeout is 30s (`screenshot.py:207`). `std::process::Command` has no built-in timeout; use a child polling loop or `wait-timeout` crate and kill the child on timeout.
- AppleScript string escaping (`_escape_applescript_string`) must escape `\` and `"` identically.
