//! Shared test helpers for `editor_behavior` integration tests.

// Several types are imported at the top level for convenience; individual tests
// may shadow them with local `use` statements, triggering unused-imports lints.
pub use hjkl_engine::rope_util::rope_to_lines_vec;
#[allow(unused_imports)]
pub use hjkl_engine::{
    Editor,
    VimMode,
    types::{
        Attrs,
        Color,
        DefaultHost,
        HighlightKind,
        Host,
        SnapshotMode,
        Style,
        Viewport,
    },
};
pub use hjkl_vim::VimEditorExt;
#[allow(unused_imports)]
pub use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

#[allow(dead_code)]
pub fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}
#[allow(dead_code)]
pub fn shift_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::SHIFT)
}
#[allow(dead_code)]
pub fn ctrl_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::CONTROL)
}

pub fn many_lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[allow(dead_code)]
pub fn prime_viewport<H: Host>(e: &mut Editor<hjkl_buffer::View, H>, height: u16) {
    e.set_viewport_height(height);
}

pub fn fresh_editor(initial: &str) -> Editor {
    let buffer = hjkl_buffer::View::from_str(initial);
    hjkl_vim::vim_editor(
        buffer,
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    )
}

// Helper: set content and ensure we are in Normal mode.
pub fn normal_editor(initial: &str) -> Editor {
    let e = fresh_editor(initial);
    // fresh_editor starts in Normal; this is just a readability alias.
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
    e
}
