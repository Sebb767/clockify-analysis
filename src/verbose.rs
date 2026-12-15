//! Global `--verbose` switch for diagnostic output (e.g. cache/API usage) on stderr.

use std::sync::atomic::{AtomicBool, Ordering};

static VERBOSE: AtomicBool = AtomicBool::new(false);

pub fn set(on: bool) {
    VERBOSE.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// Like `eprintln!`, but only prints with `--verbose`.
macro_rules! verbose {
    ($($arg:tt)*) => {
        if $crate::verbose::enabled() {
            eprintln!($($arg)*);
        }
    };
}
pub(crate) use verbose;
