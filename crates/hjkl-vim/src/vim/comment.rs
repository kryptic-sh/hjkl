//! Vim FSM: comment.
//!
//! Split out of the monolithic `vim.rs` (#267 follow-up).

use hjkl_vim_types::{
    InsertReason,
    InsertSession,
    LastChange,
    Mode,
};

use hjkl_engine::rope_util::{
    rope_line_to_str,
    rope_row_range_str,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_line,
    buf_line_chars,
    buf_set_cursor_rc,
};

/// Return the ordered (longest-first) list of line-comment prefixes for
/// `lang`. Each prefix includes one trailing space (e.g. `"// "`).
/// The same table lives in `hjkl-lang::comment` for the `gc` toggle (#187).
pub fn comment_prefixes_for_lang(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" => &["/// ", "//! ", "// "],
        "c" | "cpp" => &["// "],
        "python" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" => &["# "],
        "lua" => &["-- "],
        "sql" => &["-- "],
        "vim" | "viml" => &["\" "],
        _ => &[],
    }
}
/// Detect whether `line` starts with a known comment prefix for `lang`.
///
/// Returns `Some((indent, prefix))` where `indent` is the leading whitespace
/// of the line and `prefix` is the canonical (with trailing space) comment
/// marker. Returns `None` when the line is not a recognised comment.
pub fn detect_comment_on_line(lang: &str, line: &str) -> Option<(String, &'static str)> {
    let indent_end = line
        .char_indices()
        .find(|(_, c)| *c != ' ' && *c != '\t')
        .map_or(line.len(), |(i, _)| i);
    let indent = line[..indent_end].to_string();
    let rest = &line[indent_end..];
    for &prefix in comment_prefixes_for_lang(lang) {
        if rest.starts_with(prefix) {
            return Some((indent, prefix));
        }
        // Also match the bare prefix (line that is exactly `//` with no
        // trailing content).
        let bare = prefix.trim_end_matches(' ');
        if rest == bare || rest.starts_with(&format!("{bare} ")) {
            return Some((indent, prefix));
        }
    }
    None
}
/// A comment leader at the start of a line, as [`comment_leader`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentLeader {
    /// Characters the leader takes: indent, comment string(s), and the
    /// blanks after them.
    pub len: usize,
    /// Where the last comment string ends, before those trailing blanks.
    pub string_end: usize,
    /// The leader a line broken out of this one starts with.
    pub next: String,
}

/// The comment leader `line` starts with under vim's `'comments'` format
/// (`{flags}:{string},…`), as vim's `get_leader_len` finds it. `None` when
/// the line is not a comment. Supported flags: `b` (a blank must follow), `n` (nested,
/// `> >`), `f` (first line only: the next line gets spaces), and `s` / `m` of
/// a three-part comment (`s1:/*,mb:*` continues `/* x` with ` * `). An `e`
/// part, a comment's end, starts nothing.
pub fn comment_leader(line: &str, comments: &str, tabstop: usize) -> Option<CommentLeader> {
    let parts: Vec<(&str, &str)> = comments
        .split(',')
        .filter_map(|part| part.split_once(':'))
        .filter(|(_, string)| !string.is_empty())
        .collect();
    let chars: Vec<char> = line.chars().collect();
    let is_blank = |c: char| c == ' ' || c == '\t';
    let skip_blanks = |mut i: usize| {
        while i < chars.len() && is_blank(chars[i]) {
            i += 1;
        }
        i
    };
    let mut i = skip_blanks(0);
    let mut found: Option<(usize, usize, usize)> = None; // (part, string start, end)
    loop {
        let rest: String = chars[i..].iter().collect();
        let Some((index, (flags, string))) =
            parts.iter().enumerate().find(|(_, (flags, string))| {
                !flags.contains('e')
                    && rest.starts_with(string)
                    && (!flags.contains('b')
                        || rest[string.len()..].chars().next().is_none_or(is_blank))
            })
        else {
            break;
        };
        let start = i;
        i = skip_blanks(i + string.chars().count());
        found = Some((index, start, i));
        if !flags.contains('n') {
            break;
        }
    }
    let (index, start, end) = found?;
    let (flags, string) = parts[index];
    let string_end = start + string.chars().count();
    let leader: String = chars[..end].iter().collect();
    let next = if flags.contains('f') {
        " ".repeat(hjkl_buffer::char_col_to_visual_col(&leader, end, tabstop))
    } else if flags.contains('s') {
        // A three-part comment continues with its middle part, offset by the
        // digit in the start part's flags, and the blanks after the start.
        let offset: usize = flags.chars().find_map(|c| c.to_digit(10)).unwrap_or(0) as usize;
        let middle = parts[index + 1..]
            .iter()
            .find(|(f, _)| f.contains('m'))
            .map_or("", |(_, m)| m);
        let blanks: String = chars[string_end..end].iter().collect();
        format!("{}{middle}{blanks}", " ".repeat(offset))
    } else {
        leader
    };
    Some(CommentLeader {
        len: end,
        string_end,
        next,
    })
}
/// Given the current `row` in `buffer` and the active `settings`, return the
/// string to prepend on the new line when comment-continuation fires.
///
/// Returns `Some("<indent><prefix>")` when the row is a comment line and
/// continuation is appropriate, `None` otherwise. The caller appends the
/// string after the `\n` they are about to insert.
pub fn continue_comment(
    buffer: &hjkl_buffer::View,
    settings: &hjkl_engine::Settings,
    row: usize,
) -> Option<String> {
    if settings.filetype.is_empty() {
        return None;
    }
    let line = hjkl_engine::buf_helpers::buf_line(buffer, row)?;
    let (indent, prefix) = detect_comment_on_line(&settings.filetype, &line)?;
    Some(format!("{indent}{prefix}"))
}
/// Strip one indent unit from the beginning of `line` and insert `ch`
/// instead. Returns `true` when it consumed the keystroke (dedent +
/// insert), `false` when the caller should insert normally.
///
/// Dedent fires when:
///   - `smartindent` is on
///   - `ch` is `}` / `)` / `]`
///   - all bytes BEFORE the cursor on the current line are whitespace
///   - there is at least one full indent unit of leading whitespace
pub fn try_dedent_close_bracket<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    cursor: hjkl_buffer::Position,
    ch: char,
) -> bool {
    use hjkl_buffer::{
        Edit,
        MotionKind,
        Position,
    };

    if !ed.settings().smartindent {
        return false;
    }
    if !matches!(ch, '}' | ')' | ']') {
        return false;
    }

    let Some(line) = buf_line(ed.buffer(), cursor.row) else {
        return false;
    };

    // All chars before cursor must be whitespace.
    let before: String = line.chars().take(cursor.col).collect();
    if !before.chars().all(|c| c == ' ' || c == '\t') {
        return false;
    }
    if before.is_empty() {
        // Nothing to strip — just insert normally (cursor at col 0).
        return false;
    }

    // Compute indent unit.
    let unit_len: usize = if ed.settings().expandtab {
        if ed.settings().softtabstop > 0 {
            ed.settings().softtabstop
        } else {
            ed.settings().shiftwidth
        }
    } else {
        // Tab: one literal tab character.
        1
    };

    // Check there's at least one full unit to strip.
    let strip_len = if ed.settings().expandtab {
        // Count leading spaces; need at least `unit_len`.
        let spaces = before.chars().filter(|c| *c == ' ').count();
        if spaces < unit_len {
            return false;
        }
        unit_len
    } else {
        // noexpandtab: strip one leading tab.
        if !before.starts_with('\t') {
            return false;
        }
        1
    };

    // Delete the leading `strip_len` chars of the current line.
    ed.mutate_edit(Edit::DeleteRange {
        start: Position::new(cursor.row, 0),
        end: Position::new(cursor.row, strip_len),
        kind: MotionKind::Char,
    });
    // Insert the close bracket at column 0 (after the delete the cursor
    // is still positioned at the end of the remaining whitespace; the
    // delete moved the text so the cursor is now at col = before.len() -
    // strip_len).
    let new_col = cursor.col.saturating_sub(strip_len);
    ed.mutate_edit(Edit::InsertChar {
        at: Position::new(cursor.row, new_col),
        ch,
    });
    true
}
/// What `[count]o` / `[count]O` add after the first opened line's text: for
/// each further line, a line break, that line's `leader` (the autoindent or
/// comment leader the open put in) and `inserted` again — a typed line break
/// included, which copying only the opened row's last line lost.
pub fn open_line_repeats(leader: &str, inserted: &str, count: usize) -> String {
    // An auto-indent with nothing typed after it is dropped on each line,
    // as on the first (`drop_unused_auto_indent`).
    let leader = if inserted.is_empty() && leader.chars().all(|c| c == ' ' || c == '\t') {
        ""
    } else {
        leader
    };
    format!("\n{leader}{inserted}").repeat(count.saturating_sub(1))
}
/// The text an `i` / `a` / `I` / `A` session typed, read from where it
/// started: the buffer grew by the typed length less what `<BS>` past the
/// start removed. `None` when the rest of the buffer is not what it was
/// around that run (a cursor move typed somewhere else), and the caller
/// falls back to the text diff. The diff alone splits a repeated character
/// the wrong way: after `iab<CR>c` on `"abc"` it reads `"\nca"`, not
/// `"ab\nc"`, and `.` then breaks the line in the wrong place.
fn typed_at_start<H: hjkl_engine::types::Host>(
    session: &InsertSession,
    ed: &Editor<hjkl_buffer::View, H>,
) -> Option<String> {
    let before = &session.before_rope;
    let mut after = hjkl_engine::types::Query::rope(ed.buffer());
    // Undo the auto-wrap breaks, newest first, so the buffer reads as if
    // the text had been typed without them.
    for wrap in session.wraps.iter().rev() {
        let end = wrap.at + 1 + wrap.indent;
        if end > after.len_chars() || after.char(wrap.at) != '\n' {
            return None;
        }
        after.remove(wrap.at..end);
        after.insert(wrap.at, &wrap.blanks);
    }
    let deleted = usize::try_from(session.deleted).ok()?;
    let typed =
        usize::try_from(after.len_chars() as isize - before.len_chars() as isize + session.deleted)
            .ok()?;
    if session.start_row >= after.len_lines() {
        return None;
    }
    let start = after.line_to_char(session.start_row) + session.start_col;
    let end = start + typed;
    if end > after.len_chars() || start + deleted > before.len_chars() {
        return None;
    }
    (before.slice(..start) == after.slice(..start)
        && before.slice(start + deleted..) == after.slice(end..))
    .then(|| after.slice(start..end).to_string())
}
/// Note an Insert-mode key for [`LastChange::InsertKeys`]; `None` is a key
/// that list cannot replay, which makes the session fall back to its net
/// text. Keys replayed by `.` itself are not recorded.
pub fn record_insert_key<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    key: Option<hjkl_vim_types::InsertKey>,
) {
    // Any typed key keeps the auto-indent; `<CR>` decides for itself.
    if key != Some(hjkl_vim_types::InsertKey::Newline) {
        vim_mut(ed).auto_indent_row = None;
    }
    if vim(ed).replaying {
        return;
    }
    let state = vim_mut(ed);
    match key {
        Some(key) => {
            if let Some(keys) = state.insert_keys.as_mut() {
                keys.push(key);
            }
        }
        None => state.insert_keys = None,
    }
}
/// vim's `did_ai` removal: an auto-indent nothing was typed after is taken
/// out again when Insert mode leaves its row, so `o<Esc>` leaves an empty
/// line rather than one of blanks. Only a row that is still all blanks is
/// cleared.
pub fn drop_unused_auto_indent<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    use hjkl_buffer::{
        Edit,
        MotionKind,
        Position,
    };
    let Some(row) = vim_mut(ed).auto_indent_row.take() else {
        return;
    };
    let Some(line) = buf_line(ed.buffer(), row) else {
        return;
    };
    if line.is_empty() || !line.chars().all(|c| c == ' ' || c == '\t') {
        return;
    }
    let (cur_row, cur_col) = ed.cursor();
    ed.mutate_edit(Edit::DeleteRange {
        start: Position::new(row, 0),
        end: Position::new(row, line.chars().count()),
        kind: MotionKind::Char,
    });
    let col = if cur_row == row { 0 } else { cur_col };
    buf_set_cursor_rc(ed.buffer_mut(), cur_row, col);
}
/// vim's `start_arrow`: a cursor move inside Insert mode finishes the text
/// typed so far as its own change, and what is typed from there on is a
/// fresh `i` at the cursor, without the entry's count. `.` then repeats only
/// that, or the finished change if nothing is typed after the move
/// (`Ax<Left>y<Esc>j.` inserts `y`; `Ax<Left><Esc>j.` appends `x`). Block
/// and Replace sessions are left as they are.
pub fn restart_insert_at_cursor<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    drop_unused_auto_indent(ed);
    let Some(session) = vim(ed).insert_session.as_ref() else {
        return;
    };
    if vim(ed).replaying
        || !matches!(
            session.reason,
            InsertReason::Enter(_)
                | InsertReason::AfterChange
                | InsertReason::DeleteToEol
                | InsertReason::Open { .. }
        )
    {
        return;
    }
    if let Some(session) = vim_mut(ed).insert_session.as_mut() {
        session.count = 1;
    }
    finish_insert_session(ed);
    let (row, col) = ed.cursor();
    vim_mut(ed).insert_session = Some(InsertSession {
        count: 1,
        row_min: row,
        row_max: row,
        before_rope: hjkl_engine::types::Query::rope(ed.buffer()),
        reason: InsertReason::Enter(InsertEntry::I),
        start_row: row,
        start_col: col,
        backspaces: 0,
        deleted: 0,
        wraps: Vec::new(),
    });
    vim_mut(ed).insert_restarted = true;
    vim_mut(ed).insert_keys = Some(Vec::new());
}
pub fn finish_insert_session<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    let Some(session) = vim_mut(ed).insert_session.take() else {
        return;
    };
    let restarted = std::mem::take(&mut vim_mut(ed).insert_restarted);
    let keys = vim_mut(ed).insert_keys.take();
    let has_deletion = keys.as_ref().is_some_and(|keys| {
        keys.iter().any(|k| {
            matches!(
                k,
                hjkl_vim_types::InsertKey::Backspace
                    | hjkl_vim_types::InsertKey::CtrlW
                    | hjkl_vim_types::InsertKey::CtrlU
                    | hjkl_vim_types::InsertKey::Delete
            )
        })
    });
    let after_rope = hjkl_engine::types::Query::rope(ed.buffer());
    // Clamp both slices to their respective bounds — the buffer may have
    // grown (Enter splits rows) or shrunk (Backspace joins rows) during
    // the session, so row_max can overshoot either side.
    let before_n = session.before_rope.len_lines();
    let after_n = after_rope.len_lines();
    let after_end = session.row_max.min(after_n.saturating_sub(1));
    // The two slices must cover the same text. Every row the session added
    // (Enter) or removed (Backspace over a line break) shifts the old text
    // down or up by one, so the "before" slice ends that many rows earlier or
    // later — slicing both at `row_max` compared `"abc def"` with
    // `"aba\nbc def"` after `ia<CR>b`, saw no growth, and `.` replayed nothing.
    let row_delta = after_n as isize - before_n as isize;
    let before_end = (after_end as isize - row_delta).clamp(
        session.row_min as isize,
        before_n.saturating_sub(1) as isize,
    ) as usize;
    let before = if before_end >= session.row_min && session.row_min < before_n {
        rope_row_range_str(&session.before_rope, session.row_min, before_end)
    } else {
        String::new()
    };
    let after = if after_end >= session.row_min && session.row_min < after_n {
        rope_row_range_str(&after_rope, session.row_min, after_end)
    } else {
        String::new()
    };
    // `R` overstrike keeps the line length the same, so `extract_inserted`
    // (which only reports net growth) misses the typed text. Use the changed
    // run instead so dot-repeat retypes it.
    let backspaces = match session.reason {
        InsertReason::Enter(_) => session.backspaces,
        _ => 0,
    };
    let inserted = if matches!(session.reason, InsertReason::Replace) {
        changed_run(&before, &after)
    } else if (matches!(session.reason, InsertReason::Enter(_))
        || matches!(
            session.reason,
            InsertReason::AfterChange | InsertReason::DeleteToEol | InsertReason::Open { .. }
        ) && session.backspaces == 0)
        && let Some(typed) = typed_at_start(&session, ed)
    {
        typed
    } else {
        extract_inserted(&before, &after)
    };
    // vim `".` register — the most recent insert: its text, and its keys
    // when they delete something, since vim's `".` holds the keys.
    if !vim(ed).replaying && (!inserted.is_empty() || has_deletion) {
        vim_mut(ed).last_insert_text = Some(inserted.clone());
        vim_mut(ed).last_insert_keys = has_deletion.then(|| keys.clone()).flatten();
    }
    let open_line = matches!(session.reason, InsertReason::Open { .. });
    if session.count > 1 && !vim(ed).replaying {
        use hjkl_buffer::{
            Edit,
            Position,
        };
        if open_line {
            // `[count]o` / `[count]O` open `count` SEPARATE lines, each with the
            // typed text. The snapshot restarted once the line was open, so
            // its row there is the leader the open put in.
            let leader = rope_line_to_str(&session.before_rope, session.row_min);
            let (row, col) = ed.cursor();
            ed.mutate_edit(Edit::InsertStr {
                at: Position::new(row, col),
                text: open_line_repeats(&leader, &inserted, session.count),
            });
        } else if !inserted.is_empty() || backspaces > 0 {
            // `[count]i` / `[count]A` repeat the typed keys inline: the
            // backspaces past the start, then the text.
            for _ in 0..session.count - 1 {
                for _ in 0..backspaces {
                    generic_backspace(ed);
                }
                type_text(ed, &inserted);
            }
        }
    }
    if let InsertReason::BlockEdge {
        top,
        bot,
        col,
        pad,
        cursor_col,
        pre_pad_len,
        undo_depth_before,
    } = session.reason
    {
        // `I` / `A` from VisualBlock: replicate text across rows; cursor
        // stays at the block's LEFT column (vim leaves cursor there) —
        // NOT `col`, which for `A` is the append/typed column, one past
        // the block's right edge on a block wider than one column.
        // Ragged only ever applies to `A` (`pad == true`) — `I` is always
        // anchored at the block's LEFT column, unaffected by `$`.
        //
        // `cursor_col` is set to left-edge + 1 by both construction sites
        // (see their doc comments) because `leave_insert_to_normal_bridge`
        // unconditionally steps the cursor back one column right after
        // this returns — that step-back is what actually lands on the
        // left edge.
        let to_eol = pad && vim(ed).block_to_eol;
        if !inserted.is_empty() && !vim(ed).replaying {
            // `[count]I` / `[count]A` repeat the typed text `count` times on
            // EVERY row. The generic count-repeat branch above already
            // stacked the extra copies onto the TOP row (so `inserted` here
            // is one copy); replicate the fully-repeated run onto the rest.
            let repeated = inserted.repeat(session.count.max(1));
            if top < bot {
                replicate_block_text(ed, &repeated, top, bot, col, pad, to_eol);
            }
            // A one-row block lands on its left edge too.
            buf_set_cursor_rc(ed.buffer_mut(), top, cursor_col);
            // Record for dot-repeat (`:h v_.`, block `I`/`A`). `cols` is the
            // display width `A` appends past, from the block's left edge
            // (`cursor_col - 1`) to the column it appended at (`col`), which
            // `.` adds to the cursor's. `I` doesn't need a width (it
            // re-inserts at the cursor column), so its `cols` is a placeholder.
            let cols = if pad {
                let top_line = buf_line(ed.buffer(), top).unwrap_or_default();
                let tabstop = ed.settings().tabstop;
                let vcol = |c: usize| hjkl_buffer::char_col_to_visual_col(&top_line, c, tabstop);
                vcol(col).saturating_sub(vcol(cursor_col.saturating_sub(1)))
            } else {
                1
            };
            vim_mut(ed).last_change = Some(LastChange::VisualBlockInsert {
                text: repeated,
                rows: bot - top + 1,
                cols,
                to_eol,
                append: pad,
            });
        } else if inserted.is_empty() && pad && !vim(ed).replaying {
            // Block `A` with nothing typed (`<C-v>...A<Esc>`): nvim reverts
            // the whole no-op change, so the pad `visual_block_append_at_right`
            // pre-applied to the top row must not survive. Remove exactly the
            // pad's bytes — its range `pre_pad_len..col` was recorded before
            // padding, so no `ed.undo()` is needed (and none is safe: undo
            // would walk the tree back past the pre-`A` snapshot, reverting
            // edits made before the block command and leaving the pad on the
            // redo stack). The buffer clamps the delete to the row's current
            // length, so a row the user shrank below `col` mid-session still
            // loses only the remaining pad.
            use hjkl_buffer::{
                Edit,
                MotionKind,
                Position,
            };
            if pre_pad_len < col {
                ed.mutate_edit(Edit::DeleteRange {
                    start: Position::new(top, pre_pad_len),
                    end: Position::new(top, col),
                    kind: MotionKind::Char,
                });
            }
            // The empty block-A still pushed its pre-`A` undo boundary. If it
            // is still the most recent one (exactly one boundary was added
            // since `undo_depth_before`, so no `undobreak` motion break or
            // word-granularity break fired mid-session and the push was not
            // suppressed by an enclosing undo group), it is a no-op that
            // exactly matches the live state — consume it so the no-op
            // command leaves the undo tree untouched. Otherwise keep it: the
            // extra entries are real boundaries the user's own keystrokes
            // created.
            if ed.undo_stack_len() == undo_depth_before + 1 {
                ed.buffer().pop_committed();
            }
        }
        return;
    }
    if let InsertReason::BlockChange { top, bot, col } = session.reason {
        // `c` from VisualBlock: replicate text across rows; cursor advances
        // to `col + ins_chars` (pre-step-back) so the Esc step-back lands
        // on the last typed char (col + ins_chars - 1), matching nvim.
        // Like `I`, vim `v_b_c` (`:h v_b_c`) skips rows that don't reach
        // the block's left column rather than padding them, and the
        // replicated text always lands at the LEFT column regardless of
        // a ragged right edge — verified against `nvim --headless`.
        if !inserted.is_empty() && !vim(ed).replaying {
            if top < bot {
                replicate_block_text(ed, &inserted, top, bot, col, false, false);
                let ins_chars = inserted.chars().count();
                let line_len = buf_line_chars(ed.buffer(), top);
                let target_col = (col + ins_chars).min(line_len);
                buf_set_cursor_rc(ed.buffer_mut(), top, target_col);
            }
            // Patch the retyped text into the `VisualOp{Change, Block}` entry
            // recorded at the block-`c` start (mirrors the charwise/linewise
            // `AfterChange` patch, which `BlockChange` bypasses via its early
            // return).
            if let Some(LastChange::VisualOp { inserted: ins, .. }) =
                vim_mut(ed).last_change.as_mut()
            {
                *ins = Some(inserted);
            }
        }
        return;
    }
    if vim(ed).replaying {
        return;
    }
    // A segment restarted by a cursor move that typed nothing leaves the
    // change finished at the move in place.
    if restarted && inserted.is_empty() && backspaces == 0 {
        return;
    }
    match session.reason {
        // Keys the net text cannot stand for: `.` types them again.
        InsertReason::Enter(entry)
            if keys.as_ref().is_some_and(|keys| {
                keys.iter().any(|k| {
                    matches!(
                        k,
                        hjkl_vim_types::InsertKey::CtrlW
                            | hjkl_vim_types::InsertKey::CtrlU
                            | hjkl_vim_types::InsertKey::Delete
                    )
                })
            }) =>
        {
            vim_mut(ed).last_change = Some(LastChange::InsertKeys {
                entry,
                keys: keys.unwrap_or_default(),
                count: session.count,
            });
        }
        InsertReason::Enter(entry) => {
            vim_mut(ed).last_change = Some(LastChange::InsertAt {
                entry,
                inserted,
                count: session.count,
                backspaces,
            });
        }
        InsertReason::Open { above } => {
            vim_mut(ed).last_change = Some(LastChange::OpenLine {
                above,
                inserted,
                count: session.count,
            });
        }
        InsertReason::AfterChange => {
            if !vim(ed).replaying {
                vim_mut(ed).change_insert_keys = has_deletion.then_some(keys).flatten();
            }
            if let Some(
                LastChange::OpMotion { inserted: ins, .. }
                | LastChange::OpTextObj { inserted: ins, .. }
                | LastChange::OpMark { inserted: ins, .. }
                | LastChange::LineOp { inserted: ins, .. }
                | LastChange::GnOp { inserted: ins, .. }
                | LastChange::VisualOp { inserted: ins, .. },
            ) = vim_mut(ed).last_change.as_mut()
            {
                *ins = Some(inserted);
            }
            // Vim `:h '[` / `:h ']`: on change, `[` = start of the
            // changed range (stashed before the cut), `]` = the cursor
            // at Esc time (last inserted char, before the step-back).
            // When nothing was typed cursor still sits at the change
            // start, satisfying vim's "both at start" parity for `c<m><Esc>`.
            if let Some(start) = vim_mut(ed).change_mark_start.take() {
                let end = ed.cursor();
                ed.set_mark('[', start);
                ed.set_mark(']', end);
            }
        }
        InsertReason::DeleteToEol => {
            // `C` stashed the register it ran with before entering insert; only
            // the typed text is new here, so carry the register across rather
            // than rebuilding the change without it.
            let register = match vim(ed).last_change {
                Some(LastChange::DeleteToEol { register, .. }) => register,
                _ => None,
            };
            vim_mut(ed).last_change = Some(LastChange::DeleteToEol {
                inserted: Some(inserted),
                register,
            });
        }
        InsertReason::ReplayOnly => {}
        InsertReason::BlockEdge { .. } => unreachable!("handled above"),
        InsertReason::BlockChange { .. } => unreachable!("handled above"),
        InsertReason::Replace => {
            // `R` overstrike: dot-repeat re-overtypes the same text at the
            // cursor (vim parity — not a delete-to-EOL).
            vim_mut(ed).last_change = Some(LastChange::ReplaceMode { text: inserted });
        }
    }
}
/// Open an [`InsertSession`] and switch to Insert WITHOUT pushing an undo
/// snapshot — for callers that already pushed one before mutating the buffer
/// (`o`/`O`, `c{motion}`, `C`, visual change: push_undo → edit → enter insert),
/// so the whole operation collapses into a single undo stop.
///
/// This is the one place insert-session bookkeeping is set up;
/// [`begin_insert`] adds the entry guards plus the undo push and delegates
/// here. Insert-session state feeds undo grouping and dot-repeat, so it must
/// not be spelled out twice.
pub fn begin_insert_noundo<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
    reason: InsertReason,
) {
    let reason = if vim(ed).replaying {
        InsertReason::ReplayOnly
    } else {
        reason
    };
    let (row, col) = ed.cursor();
    vim_mut(ed).insert_session = Some(InsertSession {
        count,
        row_min: row,
        row_max: row,
        before_rope: hjkl_engine::types::Query::rope(ed.buffer()),
        reason,
        start_row: row,
        start_col: col,
        backspaces: 0,
        deleted: 0,
        wraps: Vec::new(),
    });
    vim_mut(ed).insert_keys = Some(Vec::new());
    vim_mut(ed).mode = Mode::Insert;
    vim_mut(ed).insert_want_current = false;
    // Phase 6.3: keep current_mode in sync for callers that bypass step().
    vim_mut(ed).current_mode = hjkl_engine::VimMode::Insert;
    drop_blame_if_left_normal(ed);
}
/// Enter Insert from Normal (`i`/`a`/`I`/`A`/`R`, `gi`, …): check the
/// entry guards, push the undo snapshot, then hand session setup to
/// [`begin_insert_noundo`].
pub fn begin_insert<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
    reason: InsertReason,
) {
    // `nomodifiable`: silently refuse to enter insert/replace; stay in current mode.
    if !ed.settings().modifiable {
        return;
    }
    // BLAME view: pressing `i` exits blame (drops the overlay) but stays Normal.
    if ed.view_mode() == hjkl_engine::ViewMode::Blame {
        ed.set_view_mode(hjkl_engine::ViewMode::Normal);
        return;
    }
    let record = !matches!(reason, InsertReason::ReplayOnly);
    if record {
        ed.push_undo();
    }
    begin_insert_noundo(ed, count, reason);
}
/// `:set undobreak` semantics for insert-mode motions. When the
/// toggle is on, a non-character keystroke that moves the cursor
/// (arrow keys, Home/End, mouse click) ends the current undo group
/// and starts a new one mid-session. After this, a subsequent `u`
/// in normal mode reverts only the post-break run, leaving the
/// pre-break edits in place — matching vim's behaviour.
///
/// Implementation: snapshot the current buffer onto the undo stack (the new
/// break point). What `.` repeats after the move is
/// [`restart_insert_at_cursor`]'s business, which every caller runs once
/// the cursor has moved.
///
/// During replay we skip the break — replay shouldn't pollute the
/// undo stack with intra-replay snapshots.
pub fn break_undo_group_in_insert<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    if !ed.settings().undo_break_on_motion {
        return;
    }
    if vim(ed).replaying {
        return;
    }
    if vim(ed).insert_session.is_none() {
        return;
    }
    ed.push_undo();
}
/// Word-boundary undo break for [`hjkl_engine::UndoGranularity::Word`].
///
/// Called from [`insert_char_bridge`] (before inserting `next`) and from
/// [`insert_newline_bridge`] (pass `next = '\n'`).
///
/// **Heuristic:** a break is inserted when:
/// - `next` is a non-whitespace char **and** the char immediately before
///   the cursor is whitespace (or the cursor is at column 0 but not the
///   session-start position — i.e. the user has already typed something
///   and then navigated or wrapped to column 0). This corresponds to
///   "the first character of a new word just after whitespace."
/// - `next` is `'\n'` (newline always starts a new undo unit).
///
/// **No break on the session's very first char:** `begin_insert` already
/// pushed an undo snapshot; breaking again would create an empty entry.
/// We detect "first char" by comparing the current cursor position to the
/// session's `(start_row, start_col)`.
///
/// During replay (`vim(ed).replaying`) or when there is no active insert
/// session, this is a complete no-op — the vim path is unchanged.
///
/// When `undo_granularity == InsertSession` this function returns
/// immediately, adding zero calls to the hot path.
pub fn maybe_word_undo_break<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    next: char,
) {
    use hjkl_engine::UndoGranularity;
    use hjkl_engine::buf_helpers::{
        buf_cursor_pos,
        buf_line,
    };

    // Fast-path: default (vim) granularity → no-op.
    if ed.settings().undo_granularity != UndoGranularity::Word {
        return;
    }
    // No-op during replay or when there is no active insert session.
    if vim(ed).replaying {
        return;
    }
    let Some(session) = vim(ed).insert_session.as_ref() else {
        return;
    };

    let cursor = buf_cursor_pos(ed.buffer());

    // Skip the very first inserted char (begin_insert already snapshotted).
    let is_first_pos = cursor.row == session.start_row && cursor.col == session.start_col;
    if is_first_pos {
        return;
    }

    // Newline always breaks.
    let should_break = if next == '\n' {
        true
    } else if next.is_whitespace() {
        // Whitespace chars do not start a new word.
        false
    } else {
        // Non-whitespace: break only when the char immediately before the
        // cursor is whitespace (entering a word from whitespace territory).
        let prev_char = buf_line(ed.buffer(), cursor.row)
            .as_deref()
            .and_then(|line| line.chars().nth(cursor.col.wrapping_sub(1)));
        match prev_char {
            // Previous char is whitespace → this is a word start.
            Some(p) if p.is_whitespace() => true,
            // cursor.col == 0 means we arrived here from another line:
            // that too is a word-start boundary (newline already handled
            // above for the \n itself; this handles the first char on the
            // new line after the newline was inserted as a prior break).
            None if cursor.col == 0 => false, // col-0 on first position covered by start check above
            _ => false,
        }
    };

    if should_break {
        // Reuse the existing mid-session break machinery: push a snapshot
        // and reset session.before_rope + row_min/row_max.
        ed.push_undo();
        let before_rope = hjkl_engine::types::Query::rope(ed.buffer());
        let row = cursor.row;
        if let Some(ref mut session) = vim_mut(ed).insert_session {
            session.before_rope = before_rope;
            session.row_min = row;
            session.row_max = row;
        }
    }
}
#[cfg(test)]
mod comment_continuation_tests {
    use super::*;
    use hjkl_buffer::View;
    use hjkl_engine::{
        DefaultHost,
        Editor,
        Options,
    };

    fn make_editor_with_lang(lang: &str, content: &str) -> Editor<View, DefaultHost> {
        let buf = View::from_str(content);
        let host = DefaultHost::new();
        let opts = Options {
            filetype: lang.to_string(),
            formatoptions: "ro".to_string(),
            ..Options::default()
        };
        crate::vim::vim_editor(buf, host, opts)
    }

    #[test]
    fn detect_rust_doc_comment() {
        let result = detect_comment_on_line("rust", "/// foo bar");
        assert!(result.is_some());
        let (indent, prefix) = result.unwrap();
        assert_eq!(indent, "");
        assert_eq!(prefix, "/// ");
    }

    #[test]
    fn detect_rust_inner_doc_comment() {
        let result = detect_comment_on_line("rust", "//! crate docs");
        assert!(result.is_some());
        let (_, prefix) = result.unwrap();
        assert_eq!(prefix, "//! ");
    }

    #[test]
    fn detect_rust_plain_comment() {
        let result = detect_comment_on_line("rust", "// normal comment");
        assert!(result.is_some());
        let (_, prefix) = result.unwrap();
        assert_eq!(prefix, "// ");
    }

    #[test]
    fn detect_indented_comment() {
        let result = detect_comment_on_line("rust", "    // indented");
        assert!(result.is_some());
        let (indent, prefix) = result.unwrap();
        assert_eq!(indent, "    ");
        assert_eq!(prefix, "// ");
    }

    #[test]
    fn detect_python_hash() {
        let result = detect_comment_on_line("python", "# comment");
        assert!(result.is_some());
        let (_, prefix) = result.unwrap();
        assert_eq!(prefix, "# ");
    }

    #[test]
    fn detect_lua_double_dash() {
        let result = detect_comment_on_line("lua", "-- a lua comment");
        assert!(result.is_some());
        let (_, prefix) = result.unwrap();
        assert_eq!(prefix, "-- ");
    }

    #[test]
    fn detect_non_comment_is_none() {
        assert!(detect_comment_on_line("rust", "let x = 1;").is_none());
        assert!(detect_comment_on_line("python", "x = 1").is_none());
    }

    #[test]
    fn detect_bare_double_slash_still_matches() {
        // A line that is exactly `//` with nothing after.
        assert!(detect_comment_on_line("rust", "//").is_some());
    }

    #[test]
    fn rust_doc_before_plain() {
        // `///` must match before `//`.
        let result = detect_comment_on_line("rust", "/// outer doc");
        let (_, prefix) = result.unwrap();
        assert_eq!(prefix, "/// ", "/// must match before //");
    }

    #[test]
    fn continue_comment_returns_prefix_for_comment_row() {
        let ed = make_editor_with_lang("rust", "/// hello\n");
        let cont = continue_comment(ed.buffer(), ed.settings(), 0);
        assert_eq!(cont, Some("/// ".to_string()));
    }

    #[test]
    fn continue_comment_returns_none_for_non_comment() {
        let ed = make_editor_with_lang("rust", "let x = 1;\n");
        let cont = continue_comment(ed.buffer(), ed.settings(), 0);
        assert!(cont.is_none());
    }

    #[test]
    fn continue_comment_returns_none_when_filetype_empty() {
        let buf = View::from_str("// hello\n");
        let host = DefaultHost::new();
        // filetype defaults to "" in Options::default().
        let ed = crate::vim::vim_editor(buf, host, Options::default());
        let cont = continue_comment(ed.buffer(), ed.settings(), 0);
        assert!(cont.is_none());
    }
}
#[cfg(test)]
mod comment_toggle_tests {
    use super::*;
    use hjkl_buffer::View;
    use hjkl_engine::{
        DefaultHost,
        Editor,
        Options,
    };

    fn make_rust_editor(content: &str) -> Editor<View, DefaultHost> {
        let buf = View::from_str(content);
        let host = DefaultHost::new();
        let opts = Options {
            filetype: "rust".to_string(),
            ..Options::default()
        };
        crate::vim::vim_editor(buf, host, opts)
    }

    fn line(ed: &Editor<View, DefaultHost>, row: usize) -> String {
        buf_line(ed.buffer(), row).unwrap_or_default()
    }

    // ── gcc: toggle comment on current line ──────────────────────────────────

    #[test]
    fn gcc_comments_rust_line() {
        let mut ed = make_rust_editor("let x = 1;");
        ed.toggle_comment_range(0, 0);
        assert_eq!(line(&ed, 0), "// let x = 1;");
    }

    #[test]
    fn gcc_uncomments_rust_line() {
        let mut ed = make_rust_editor("// let x = 1;");
        ed.toggle_comment_range(0, 0);
        assert_eq!(line(&ed, 0), "let x = 1;");
    }

    #[test]
    fn gcc_indent_preserving() {
        // Marker inserted after leading whitespace, not at column 0.
        let mut ed = make_rust_editor("    let x = 1;");
        ed.toggle_comment_range(0, 0);
        assert_eq!(line(&ed, 0), "    // let x = 1;");
    }

    #[test]
    fn gcc_indent_preserving_uncomment() {
        let mut ed = make_rust_editor("    // let x = 1;");
        ed.toggle_comment_range(0, 0);
        assert_eq!(line(&ed, 0), "    let x = 1;");
    }

    // ── Multi-line toggle ────────────────────────────────────────────────────

    #[test]
    fn toggle_multi_line_all_uncommented() {
        let content = "let a = 1;\nlet b = 2;\nlet c = 3;";
        let mut ed = make_rust_editor(content);
        ed.toggle_comment_range(0, 2);
        assert_eq!(line(&ed, 0), "// let a = 1;");
        assert_eq!(line(&ed, 1), "// let b = 2;");
        assert_eq!(line(&ed, 2), "// let c = 3;");
    }

    #[test]
    fn toggle_multi_line_all_commented() {
        let content = "// let a = 1;\n// let b = 2;\n// let c = 3;";
        let mut ed = make_rust_editor(content);
        ed.toggle_comment_range(0, 2);
        assert_eq!(line(&ed, 0), "let a = 1;");
        assert_eq!(line(&ed, 1), "let b = 2;");
        assert_eq!(line(&ed, 2), "let c = 3;");
    }

    // ── Mixed state → all gets commented (vim-commentary parity) ────────────

    #[test]
    fn toggle_mixed_state_comments_all() {
        // 3 uncommented + 2 commented → all 5 get commented.
        let content = "let a = 1;\n// let b = 2;\nlet c = 3;\n// let d = 4;\nlet e = 5;";
        let mut ed = make_rust_editor(content);
        ed.toggle_comment_range(0, 4);
        for r in 0..5 {
            assert!(
                line(&ed, r).trim_start().starts_with("//"),
                "row {r} not commented: {:?}",
                line(&ed, r)
            );
        }
    }

    // ── Blank lines skipped ──────────────────────────────────────────────────

    #[test]
    fn blank_lines_not_commented() {
        let content = "let a = 1;\n\nlet b = 2;";
        let mut ed = make_rust_editor(content);
        ed.toggle_comment_range(0, 2);
        assert_eq!(line(&ed, 0), "// let a = 1;");
        assert_eq!(line(&ed, 1), ""); // blank — untouched
        assert_eq!(line(&ed, 2), "// let b = 2;");
    }

    // ── Python hash comments ─────────────────────────────────────────────────

    #[test]
    fn python_comment_toggle() {
        let buf = View::from_str("x = 1\ny = 2");
        let host = DefaultHost::new();
        let opts = Options {
            filetype: "python".to_string(),
            ..Options::default()
        };
        let mut ed = crate::vim::vim_editor(buf, host, opts);
        ed.toggle_comment_range(0, 1);
        assert_eq!(line(&ed, 0), "# x = 1");
        assert_eq!(line(&ed, 1), "# y = 2");
        // Toggle back.
        ed.toggle_comment_range(0, 1);
        assert_eq!(line(&ed, 0), "x = 1");
        assert_eq!(line(&ed, 1), "y = 2");
    }

    // ── commentstring override ───────────────────────────────────────────────

    #[test]
    fn commentstring_override_via_setting() {
        let buf = View::from_str("hello world");
        let host = DefaultHost::new();
        let opts = Options {
            filetype: "rust".to_string(),
            ..Options::default()
        };
        let mut ed = crate::vim::vim_editor(buf, host, opts);
        // Override with a custom marker.
        ed.settings_mut().commentstring = "# %s".to_string();
        ed.toggle_comment_range(0, 0);
        assert_eq!(line(&ed, 0), "# hello world");
    }

    // ── Unknown language → no-op ─────────────────────────────────────────────

    #[test]
    fn unknown_lang_no_op() {
        let buf = View::from_str("hello");
        let host = DefaultHost::new();
        let opts = Options::default(); // filetype = ""
        let mut ed = crate::vim::vim_editor(buf, host, opts);
        ed.toggle_comment_range(0, 0);
        // Should be unchanged — no comment string for "".
        assert_eq!(line(&ed, 0), "hello");
    }
}
#[cfg(test)]
mod block_edge_insert_tests {
    use hjkl_buffer::View;
    use hjkl_engine::{
        DefaultHost,
        Editor,
        Input,
        Key,
        Options,
    };

    fn inp(key: Key) -> Input {
        Input {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    fn ctrl(key: Key) -> Input {
        Input {
            key,
            ctrl: true,
            alt: false,
            shift: false,
        }
    }

    fn lines_of(ed: &Editor<View, DefaultHost>) -> Vec<String> {
        ed.buffer()
            .rope()
            .lines()
            .map(|s| {
                let s = s.to_string();
                s.strip_suffix('\n').map(str::to_string).unwrap_or(s)
            })
            .collect()
    }

    /// Block `A` with nothing typed (`<C-v>kA<Esc>`) must leave the buffer
    /// exactly as it was (nvim parity): the pad `visual_block_append_at_right`
    /// pre-applied to the top row is removed on the empty Esc. The pad is
    /// removed byte-for-byte (its range `pre_pad_len..col` is recorded before
    /// padding) — NEVER via `ed.undo()`, which walks the undo tree back past
    /// the pre-`A` snapshot. That means edits made BEFORE the block command
    /// survive, and the undo tree ends up untouched: no no-op `u` entry, no
    /// padded state on the redo stack.
    #[test]
    fn empty_block_append_esc_restores_buffer_and_undo() {
        let mut ed = crate::vim::vim_editor(
            View::from_str("ab\nabcdef"),
            DefaultHost::new(),
            Options::default(),
        );
        // Scenario 1 — fresh buffer. Block rows 0..1 at column 5: the top row
        // "ab" (2 chars) is shorter than the append column 6, so `A` pads it
        // to "ab    " before the insert session starts. Nothing typed, Esc.
        ed.jump_cursor(1, 5);
        crate::dispatch_input(&mut ed, ctrl(Key::Char('v')));
        crate::dispatch_input(&mut ed, inp(Key::Char('k')));
        crate::dispatch_input(&mut ed, inp(Key::Char('A')));
        crate::dispatch_input(&mut ed, inp(Key::Esc));
        assert_eq!(
            lines_of(&ed),
            ["ab".to_string(), "abcdef".to_string()],
            "empty block A must leave the buffer byte-identical to pre-A (pad removed)"
        );
        assert_eq!(
            ed.undo_stack_len(),
            0,
            "empty block A must not leave a no-op undo entry"
        );
        assert!(
            ed.buffer().redo_stack_is_empty(),
            "empty block A must not leave the pad on the redo stack"
        );

        // Scenario 2 — prior edits before the block command. Type `x` at the
        // start of row 0 and exit insert, then run the same empty block-A.
        // The typed `x` is NOT part of the block-A operation and must survive:
        // the flawed `ed.undo()` fix reverted it together with the pad.
        ed.jump_cursor(0, 0);
        crate::dispatch_input(&mut ed, inp(Key::Char('i')));
        crate::dispatch_input(&mut ed, inp(Key::Char('x')));
        crate::dispatch_input(&mut ed, inp(Key::Esc));
        assert_eq!(
            lines_of(&ed),
            ["xab".to_string(), "abcdef".to_string()],
            "sanity: the prior edit landed"
        );
        assert_eq!(
            ed.undo_stack_len(),
            1,
            "sanity: one undo boundary for the x edit"
        );
        ed.jump_cursor(1, 5);
        crate::dispatch_input(&mut ed, ctrl(Key::Char('v')));
        crate::dispatch_input(&mut ed, inp(Key::Char('k')));
        crate::dispatch_input(&mut ed, inp(Key::Char('A')));
        crate::dispatch_input(&mut ed, inp(Key::Esc));
        assert_eq!(
            lines_of(&ed),
            ["xab".to_string(), "abcdef".to_string()],
            "the prior edit must survive the empty block A"
        );
        assert_eq!(
            ed.undo_stack_len(),
            1,
            "empty block A must consume its own undo boundary, leaving only the prior edit's"
        );
        assert!(
            ed.buffer().redo_stack_is_empty(),
            "empty block A must not leave the pad on the redo stack"
        );
        // One `u` reverts exactly the prior edit — proof the block-A command
        // left no trace in the undo history.
        ed.undo();
        assert_eq!(
            lines_of(&ed),
            ["ab".to_string(), "abcdef".to_string()],
            "one undo must revert exactly the prior edit"
        );
        assert_eq!(ed.undo_stack_len(), 0);
    }
}
