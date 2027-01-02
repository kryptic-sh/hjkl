//! `:put`, pasting a register linewise.

use super::super::App;

impl App {
    /// `:[range]put[!] [{reg}]` — paste register contents linewise at the
    /// addressed line (B3). `target_line` is the range's resolved 1-based
    /// line address (`Some(0)` is vim's special "before line 1" address for
    /// `:0put`; `None` means no range was given — use the cursor's line).
    /// Without `!`: paste below the addressed line. With `!`: paste above.
    /// Cursor lands on the first non-blank of the LAST pasted line
    /// (verified against real nvim).
    pub(super) fn do_put_register(&mut self, reg: char, above: bool, target_line: Option<usize>) {
        use hjkl_buffer::{
            Edit,
            Position,
        };
        // Register bank is a session-shared Arc, same one the active editor
        // is wired to — read it directly (#151 Stage 2b, rule 4).
        let slot_text = self
            .registers
            .lock()
            .unwrap()
            .read(reg)
            .map(|s| s.text.clone())
            .unwrap_or_default();
        if slot_text.is_empty() {
            self.bus.warn(format!("E: register \"{reg}\" is empty"));
            return;
        }
        // Strip trailing newline that linewise yanks carry so we don't
        // introduce a blank line at the end.
        let text = slot_text.trim_end_matches('\n').to_string();
        let pasted_lines = text.matches('\n').count() + 1;
        // Defense in depth: the `:put` needs gate already refuses a
        // `nomodifiable` buffer and the blame view before this effect runs,
        // and `do_put_register` has no other caller. The check stays so a
        // future caller still bails before taking the editor or pushing
        // undo.
        if self.refuse_unmodifiable() {
            return;
        }
        // The focused window's own editor is the right (and only meaningfully
        // cursor-visible) target for the paste (#151 Stage 2b — was the slot
        // bridge editor).
        let editor = self.active_editor_mut();
        // One undo step for the whole paste.
        editor.push_undo();
        let (cursor_row, _) = editor.cursor();
        // Resolve the 1-based target line: an explicit range wins, else the
        // cursor's own line (1-based). `0` (`:0put`) always means "before
        // line 1", regardless of `above` — there's no "line -1" to paste
        // after, so the bang flag is moot for that address (verified
        // against real nvim: `:0put` and `:0put!` produce identical output).
        let target_line_1based = target_line.unwrap_or(cursor_row + 1);
        // `first_pasted_row`: the 0-based row the pasted text's FIRST line
        // lands on, used both to perform the edit and to place the cursor
        // afterward.
        let first_pasted_row = if target_line_1based == 0 {
            editor.mutate_edit(Edit::InsertStr {
                at: Position::new(0, 0),
                text: format!("{text}\n"),
            });
            0
        } else {
            let row = target_line_1based - 1;
            if above {
                editor.mutate_edit(Edit::InsertStr {
                    at: Position::new(row, 0),
                    text: format!("{text}\n"),
                });
                row
            } else {
                let paste_rope = editor.buffer().rope();
                let line_len = hjkl_buffer::rope_line_str(&paste_rope, row).chars().count();
                editor.mutate_edit(Edit::InsertStr {
                    at: Position::new(row, line_len),
                    text: format!("\n{text}"),
                });
                row + 1
            }
        };
        // Cursor → first non-blank of the LAST pasted line, clamped to the
        // buffer as defence against a refused or short buffer.
        let last_pasted_row = (first_pasted_row + pasted_lines - 1)
            .min(editor.buffer().row_count().saturating_sub(1));
        let last_line_col = {
            let rope = editor.buffer().rope();
            let line = hjkl_buffer::rope_line_str(&rope, last_pasted_row);
            line.chars().position(|c| !c.is_whitespace()).unwrap_or(0)
        };
        editor.jump_cursor(last_pasted_row, last_line_col);
    }
}
