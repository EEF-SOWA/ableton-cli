//! Ctrl-C handling that matches Python's `KeyboardInterrupt` behavior for long-running session commands.

use std::sync::atomic::{AtomicBool, Ordering};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod ffi {
    pub const SIGINT: i32 = 2;
    pub const SIG_ERR: usize = usize::MAX;

    unsafe extern "C" {
        pub fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
        pub fn _exit(status: i32) -> !;
    }
}

#[cfg(unix)]
extern "C" fn record_interrupt(_signum: i32) {
    // A second Ctrl-C aborts cleanup RPCs stuck on a hung Live.
    if INTERRUPTED.swap(true, Ordering::SeqCst) {
        // SAFETY: `_exit` is async-signal-safe.
        unsafe { ffi::_exit(130) }
    }
}

#[cfg(unix)]
fn install(handler: extern "C" fn(i32)) {
    // SAFETY: every handler passed here only touches an atomic or calls `_exit`.
    if unsafe { ffi::signal(ffi::SIGINT, handler) } == ffi::SIG_ERR {
        eprintln!("warning: could not install the Ctrl-C handler");
    }
}

#[cfg(unix)]
extern "C" fn exit_success(_signum: i32) {
    // SAFETY: `_exit` is async-signal-safe; stdout is line-buffered, so emitted lines are already written.
    unsafe { ffi::_exit(0) }
}

/// The first Ctrl-C only sets a flag, so capture waits stop early and their cleanup still runs.
pub fn record_on_interrupt() {
    #[cfg(unix)]
    install(record_interrupt);
}

/// Ctrl-C exits with 0, like `session watch` and `session events` in Python.
pub fn exit_success_on_interrupt() {
    #[cfg(unix)]
    install(exit_success);
}

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// The original's silent exit 130 for a `KeyboardInterrupt` that reaches the top level.
pub fn exit_if_interrupted() {
    if interrupted() {
        std::process::exit(130);
    }
}
