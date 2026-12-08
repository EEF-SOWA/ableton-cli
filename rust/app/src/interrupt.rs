//! Ctrl-C handling that matches Python's `KeyboardInterrupt` behavior for long-running session commands.

use std::sync::atomic::{AtomicBool, Ordering};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod ffi {
    pub const SIGINT: i32 = 2;

    unsafe extern "C" {
        pub fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
        pub fn _exit(status: i32) -> !;
    }
}

#[cfg(unix)]
extern "C" fn record_interrupt(_signum: i32) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
extern "C" fn exit_success(_signum: i32) {
    // SAFETY: `_exit` is async-signal-safe; stdout is line-buffered, so emitted lines are already written.
    unsafe { ffi::_exit(0) }
}

/// Ctrl-C only sets a flag, so capture waits stop early and their cleanup still runs.
pub fn record_on_interrupt() {
    #[cfg(unix)]
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        ffi::signal(ffi::SIGINT, record_interrupt);
    }
}

/// Ctrl-C exits with 0, like `session watch` and `session events` in Python.
pub fn exit_success_on_interrupt() {
    #[cfg(unix)]
    // SAFETY: the handler only calls the async-signal-safe `_exit`.
    unsafe {
        ffi::signal(ffi::SIGINT, exit_success);
    }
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
