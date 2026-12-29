//! Thread-local counter tracking initial parses for test assertions.

use std::cell::Cell;

thread_local! {
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

/// Increment the thread-local parse counter. Called from `parse_initial`.
pub(super) fn increment() {
    COUNT.with(|c| c.set(c.get() + 1));
}

/// Read the current counter value.
pub fn get() -> u64 {
    COUNT.with(|c| c.get())
}

/// Reset the counter to zero.
pub fn reset() {
    COUNT.with(|c| c.set(0));
}
