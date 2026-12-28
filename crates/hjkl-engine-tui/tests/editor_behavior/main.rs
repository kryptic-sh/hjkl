//! Integration tests for [`hjkl_engine::Editor`] behaviour.
//!
//! Relocated from `hjkl-engine/src/editor.rs`'s `#[cfg(all(test, feature = "crossterm"))]
//! mod tests` as part of #162 phase 3. Engine is now a fully agnostic core with zero
//! toolkit dependencies; this test suite provides the terminal-key harness (in `harness`)
//! the tests previously relied on.
//!
//! Note: the `key()`, `shift_key()`, and `ctrl_key()` helpers in `harness` are defined for
//! parity with the original test module. Most tests exercise `Editor` methods directly
//! without dispatching through the vim FSM.

mod harness;
mod indent_filter;
mod insert;
mod marks_macros;
mod motions;
mod mouse;
mod normal;
mod visual;
