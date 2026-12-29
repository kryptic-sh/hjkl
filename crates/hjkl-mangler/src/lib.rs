//! `hjkl-mangler` — external formatter dispatch for hjkl.
//!
//! Wraps `rustfmt`, `prettier`, `gofmt`, `ruff`, `stylua`, `shfmt`, `taplo`
//! and friends behind a single [`Formatter`] trait. The app calls
//! [`formatter_for_path`] to look up a formatter by file extension, then
//! either calls [`Formatter::format`] synchronously (blocking up to 30 s)
//! or submits a [`FormatJob`] to a [`FormatWorker`] for async dispatch.
//!
//! # Range support
//!
//! Formatters that have native range arguments (`prettier`, `stylua`, `ruff`)
//! honour an optional [`RangeSpec`] passed to [`Formatter::format`].  All
//! three tools return the **whole file** with only the in-range region
//! reformatted, so the install path is a simple `set_content_undoable` for
//! every formatter — no diff-splice post-processing needed.
//!
//! Formatters without native range support (`rustfmt`, `gofmt`, `shfmt`,
//! `taplo`) ignore the `range` argument and always reformat the whole file.
//!
//! # Timeout
//!
//! [`Formatter::format`] blocks the calling thread for at most 30 seconds.
//! The implementation polls [`std::process::Child::try_wait`] in a tight
//! spin-loop with 5 ms sleeps. This is intentionally simple.
//!
//! # Async dispatch
//!
//! [`FormatWorker`] moves formatter invocations off the UI thread. Construct
//! one via [`FormatWorker::spawn`], submit jobs via [`FormatWorker::submit`],
//! and drain results each event-loop tick via [`FormatWorker::try_recv`].
//! Per-buffer deduplication ensures that repeated `=` presses while a slow
//! formatter is still running replace the pending job rather than enqueue N.
//!
//! # Adding a formatter
//!
//! 1. Implement [`Formatter`] (or reuse [`StdinFormatter`]).
//! 2. Add an entry to [`formatter_for_path`].

mod formatters;
mod probe;
mod range;
mod worker;

pub use formatters::FormatError;
pub use formatters::Formatter;
pub use formatters::PrettierFormatter;
pub use formatters::RuffFormatter;
pub use formatters::RustFormatter;
pub use formatters::StdinFormatter;
pub use formatters::StyluaFormatter;
pub use formatters::formatter_for_path;
pub use probe::is_tool_installed;
pub use probe::probe_tool;
pub use range::RangeSpec;
pub use range::row_range_to_byte_range;
pub use worker::BufferId;
pub use worker::FormatJob;
pub use worker::FormatResult;
pub use worker::FormatWorker;
