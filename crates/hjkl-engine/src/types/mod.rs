//! Core types for the engine trait surface.
//!
//! These are introduced alongside the legacy sqeel-vim public API. The
//! trait extraction (phase 5) progressively rewires the existing FSM and
//! Editor to operate on `Selection` / `SelectionSet` / `Edit` / `Pos`.
//! Until that work lands, the legacy types in [`crate::editor`] remain
//! authoritative.

// `Pos`, `Edit` (as `EngineEdit`), `ContentEdit`, and `FoldOp` now live in
// `hjkl-buffer` so `Buffer` can own per-buffer engine state without a
// circular dependency. Re-exported here so all existing call sites compile
// without change.
pub use hjkl_buffer::ContentEdit;
pub use hjkl_buffer::EngineEdit as Edit;
pub use hjkl_buffer::FoldOp;
pub use hjkl_buffer::Pos;

mod buffer_traits;
mod error;
mod host;
mod input;
mod options;
mod selection;
mod snapshot;
mod style;

pub(crate) use buffer_traits::sealed;
pub use buffer_traits::{
    BufferEdit,
    Cursor,
    FoldProvider,
    NoopFoldProvider,
    Query,
    Search,
    View,
};
pub use error::EngineError;
pub use host::{
    BufferId,
    CursorShape,
    DefaultHost,
    Host,
    Viewport,
};
pub use input::{
    Input,
    InsertDir,
    Modifiers,
    MouseEvent,
    MouseKind,
    ScrollDir,
    SpecialKey,
};
pub use options::{
    DiagInlineMode,
    FoldMethod,
    ListChars,
    OptionValue,
    Options,
    SignColumnMode,
    WrapMode,
};
pub use selection::{
    Selection,
    SelectionKind,
    SelectionSet,
};
pub use snapshot::{
    EditorSnapshot,
    RenderFrame,
    SnapshotMode,
};
pub use style::{
    Attrs,
    Color,
    Highlight,
    HighlightKind,
    Style,
};

/// Vim editor mode. Distinct from the legacy [`crate::VimMode`] — that one
/// is the host-facing status-line summary; this is the engine's internal
/// state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    Replace,
    Command,
    OperatorPending,
}

pub const SEARCH_HISTORY_MAX: usize = 100;
pub const CHANGE_LIST_MAX: usize = 100;

/// Max jumplist depth. Matches vim default.
pub const JUMPLIST_MAX: usize = 100;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_constructors() {
        let p = Pos::new(0, 5);
        assert_eq!(Edit::insert(p, "x").range, p..p);
        assert!(Edit::insert(p, "x").replacement == "x");
        assert!(Edit::delete(p..p).replacement.is_empty());
    }
}
