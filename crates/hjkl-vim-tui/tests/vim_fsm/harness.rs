//! Shared test helpers for `vim_fsm` integration tests.

pub use hjkl_engine::rope_util::rope_to_lines_vec;
pub use hjkl_engine::{
    Editor,
    Host,
    VimMode,
};
pub use hjkl_vim::VimEditorExt;
pub use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

pub fn run_keys<H: hjkl_engine::types::Host>(e: &mut Editor<hjkl_buffer::View, H>, keys: &str) {
    // Minimal notation:
    //   <Esc> <CR> <BS> <Left/Right/Up/Down> <C-x>
    //   anything else = single char
    let mut iter = keys.chars();
    while let Some(c) = iter.next() {
        if c == '<' {
            let mut tag = String::new();
            for ch in iter.by_ref() {
                if ch == '>' {
                    break;
                }
                tag.push(ch);
            }
            let ev = match tag.as_str() {
                "Esc" => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                "CR" => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                "BS" => KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                "Space" => KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                "Up" => KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
                "Down" => KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                "Left" => KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
                "Right" => KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                // Vim-style literal `<` escape so tests can type
                // the outdent operator without colliding with the
                // `<tag>` notation this helper uses for special keys.
                "lt" => KeyEvent::new(KeyCode::Char('<'), KeyModifiers::NONE),
                s if s.starts_with("C-") => {
                    let ch = s.chars().nth(2).unwrap();
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
                }
                _ => continue,
            };
            hjkl_vim_tui::handle_key(e, &ev);
        } else {
            let mods = if c.is_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            hjkl_vim_tui::handle_key(e, &KeyEvent::new(KeyCode::Char(c), mods));
        }
    }
}

pub fn editor_with(content: &str) -> Editor {
    // Tests historically assume shiftwidth=2 (sqeel-derived). The 0.1.0
    // SPEC default is shiftwidth=8 (vim-faithful). Keep these tests on
    // the legacy 2-space rhythm so the indent/outdent assertions don't
    // churn.
    let opts = hjkl_engine::Options {
        shiftwidth: 2,
        ..hjkl_engine::Options::default()
    };
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        opts,
    );
    e.set_content(content);
    e
}

pub fn editor_with_rows(n: usize, viewport: u16) -> Editor {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        hjkl_engine::Options::default(),
    );
    let body = (0..n)
        .map(|i| format!("  line{}", i))
        .collect::<Vec<_>>()
        .join("\n");
    e.set_content(&body);
    e.set_viewport_height(viewport);
    e
}

pub fn editor_with_wrap_lines(lines: &[&str], viewport: u16, text_width: u16) -> Editor {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        hjkl_engine::Options::default(),
    );
    e.set_content(&lines.join("\n"));
    e.set_viewport_height(viewport);
    let v = e.host_mut().viewport_mut();
    v.height = viewport;
    v.width = text_width;
    v.text_width = text_width;
    v.wrap = hjkl_buffer::Wrap::Char;
    e.settings_mut().wrap = hjkl_buffer::Wrap::Char;
    e
}
