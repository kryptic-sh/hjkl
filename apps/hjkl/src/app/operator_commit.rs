//! Operator chords: applying the operator over what the chord named.

use super::App;
use super::Origin;
use hjkl_vim::VimEditorExt;

impl App {
    /// Run `<op><motion>`; `!` opens the filter prompt, `=` goes to the formatter.
    pub(super) fn commit_op_motion(
        &mut self,
        op: hjkl_vim::OperatorKind,
        motion_key: char,
        total_count: usize,
        origin: Origin,
    ) {
        self.finish_pending_state();
        // Filter with motion (!<motion>): resolve the row range, then
        // open the filter prompt so the user can type the shell command.
        if op == hjkl_vim::OperatorKind::Filter {
            if let Some((top, bot)) = self
                .active_editor_mut()
                .range_for_op_motion(motion_key, total_count)
            {
                tracing::debug!(top, bot, "filter operator: opening prompt for motion range");
                self.open_filter_prompt(top, bot, self.key_prompt_origin(origin));
            }
            return;
        }
        // AutoIndent with motion (=<motion>): dry-run the motion to
        // find the row range, then submit the async formatter.
        // Falls back to dumb algo when no formatter is registered.
        let apply = |app: &mut Self| {
            app.active_editor_mut().apply_op_motion(
                super::event_loop::op_kind_to_operator(op),
                motion_key,
                total_count,
            );
        };
        if op == hjkl_vim::OperatorKind::AutoIndent {
            let range = self
                .active_editor_mut()
                .range_for_op_motion(motion_key, total_count)
                .map(|(r0, r1)| hjkl_mangler::RangeSpec {
                    start_row: r0,
                    end_row: r1,
                });
            self.format_or_auto_indent(range, apply);
        } else {
            apply(self);
        }
        self.sync_after_engine_mutation();
    }

    /// Run a doubled operator (`dd`, `==`, `!!`) over lines from the cursor.
    pub(super) fn commit_op_double(
        &mut self,
        op: hjkl_vim::OperatorKind,
        total_count: usize,
        origin: Origin,
    ) {
        self.finish_pending_state();
        // Filter (!!): open the filter prompt for the current line range.
        // `!!` filters `total_count` lines starting at the cursor.
        if op == hjkl_vim::OperatorKind::Filter {
            let cursor_row = self.active_editor().cursor().0;
            let bot_row = cursor_row
                .saturating_add(total_count.max(1))
                .saturating_sub(1);
            tracing::debug!(
                cursor_row,
                bot_row,
                "filter operator: opening prompt for double (!!)"
            );
            self.open_filter_prompt(cursor_row, bot_row, self.key_prompt_origin(origin));
            return;
        }
        // AutoIndent (==): submit async formatter with cursor-row range.
        // Falls back to dumb algo when no formatter is registered.
        let apply = |app: &mut Self| {
            app.active_editor_mut()
                .apply_op_double(super::event_loop::op_kind_to_operator(op), total_count);
        };
        if op == hjkl_vim::OperatorKind::AutoIndent {
            let cursor_row = self.active_editor().cursor().0;
            let end_row = cursor_row.saturating_add(total_count).saturating_sub(1);
            let range = hjkl_mangler::RangeSpec {
                start_row: cursor_row,
                end_row,
            };
            self.format_or_auto_indent(Some(range), apply);
        } else {
            apply(self);
        }
        self.sync_after_engine_mutation();
    }

    /// Run `<op>i<ch>` or `<op>a<ch>`.
    pub(super) fn commit_op_text_obj(
        &mut self,
        op: hjkl_vim::OperatorKind,
        ch: char,
        inner: bool,
        total_count: usize,
    ) {
        self.finish_pending_state();
        // AutoIndent text-obj (=ap, =i{, etc): dry-run text-object
        // range query, then submit the async formatter if applicable.
        let apply = |app: &mut Self| {
            app.active_editor_mut().apply_op_text_obj(
                super::event_loop::op_kind_to_operator(op),
                ch,
                inner,
                total_count,
            );
        };
        if op == hjkl_vim::OperatorKind::AutoIndent {
            let range = self
                .active_editor()
                .range_for_op_text_obj(ch, inner, total_count)
                .map(|(r0, r1)| hjkl_mangler::RangeSpec {
                    start_row: r0,
                    end_row: r1,
                });
            self.format_or_auto_indent(range, apply);
        } else {
            apply(self);
        }
        self.sync_after_engine_mutation();
    }

    /// Run `<op>g<ch>`.
    pub(super) fn commit_op_g(&mut self, op: hjkl_vim::OperatorKind, ch: char, total_count: usize) {
        self.finish_pending_state();
        // AutoIndent g-motion (=gg, =gj, etc): dry-run g-motion range
        // query, then submit the async formatter if applicable.
        let apply = |app: &mut Self| {
            app.active_editor_mut().apply_op_g(
                super::event_loop::op_kind_to_operator(op),
                ch,
                total_count,
            );
        };
        if op == hjkl_vim::OperatorKind::AutoIndent {
            let range = self
                .active_editor_mut()
                .range_for_op_g(ch, total_count)
                .map(|(r0, r1)| hjkl_mangler::RangeSpec {
                    start_row: r0,
                    end_row: r1,
                });
            self.format_or_auto_indent(range, apply);
        } else {
            apply(self);
        }
        self.sync_after_engine_mutation();
    }

    /// Run `<op>f<ch>` and its `F`, `t` and `T` forms.
    pub(super) fn commit_op_find(
        &mut self,
        op: hjkl_vim::OperatorKind,
        ch: char,
        forward: bool,
        till: bool,
        total_count: usize,
    ) {
        self.finish_pending_state();
        self.active_editor_mut().apply_op_find(
            super::event_loop::op_kind_to_operator(op),
            ch,
            forward,
            till,
            total_count,
        );
        if let Some((top, bot)) = self.active_editor_mut().take_last_indent_range() {
            self.indent_flash = Some(super::IndentFlash {
                top,
                bot,
                started_at: std::time::Instant::now(),
            });
        }
        self.sync_after_engine_mutation();
    }

    /// Run `<op>'<ch>` or `` <op>`<ch> ``.
    pub(super) fn commit_op_mark(&mut self, op: hjkl_vim::OperatorKind, ch: char, linewise: bool) {
        self.finish_pending_state();
        self.active_editor_mut().apply_op_mark(
            super::event_loop::op_kind_to_operator(op),
            ch,
            linewise,
        );
        if let Some((top, bot)) = self.active_editor_mut().take_last_indent_range() {
            self.indent_flash = Some(super::IndentFlash {
                top,
                bot,
                started_at: std::time::Instant::now(),
            });
        }
        self.sync_after_engine_mutation();
    }
}
