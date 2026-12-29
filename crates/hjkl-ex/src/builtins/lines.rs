//! Line-editing (`:put`, `:yank`, `:join`, `:delete`, `:move`, `:copy`) built-in ex commands.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- put -------------------------------------------------------------------

/// `:[range]put [{reg}]` / `:[range]pu` — paste a register's contents
/// linewise below the addressed line (the range's last address, or the
/// cursor line when no range was given).
///
/// Without `!`: paste below the addressed line.
/// With `!`: paste above the addressed line.
/// Default register when no arg: `"` (unnamed).
///
/// `:0put[!]` (the special "before line 1" address) does NOT reach this
/// handler through the normal range-parsing path — `parse_range`'s
/// `resolve_address` clamps a literal `0` to line 1 for every command
/// except the insertion-point ones (`:h :0`), so `try_dispatch` special-
/// cases `:0put`/`:0pu` before generic range parsing (see `lib.rs`).
pub(super) fn put_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    let reg = args.trim().chars().next().unwrap_or('"');
    Some(ExEffect::PutRegister {
        reg,
        above: false,
        target_line: range.map(|r| r.end_one_based()),
    })
}

pub(super) fn put_above_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    let reg = args.trim().chars().next().unwrap_or('"');
    Some(ExEffect::PutRegister {
        reg,
        above: true,
        target_line: range.map(|r| r.end_one_based()),
    })
}

// ---- register/count arg parsing (shared by :y and :d) ----------------------

/// Parse a `[{register}] [count]` ex-command argument tail (e.g. `:y a 3` /
/// `:y a3` / `:y 3` / `:y a` / `:y`). Verified against nvim v0.12.4: a
/// non-digit first char is a register selector (optionally immediately
/// followed by digits, no space required); a digit-first tail is a bare
/// count with no register.
fn parse_reg_count(args: &str) -> Result<(Option<char>, Option<usize>), String> {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return Ok((None, None));
    }
    let mut chars = trimmed.chars();
    let first = chars.next().expect("trimmed is non-empty");
    if first.is_ascii_digit() {
        return match trimmed.parse::<usize>() {
            Ok(n) if n > 0 => Ok((None, Some(n))),
            _ => Err(format!("invalid count: {trimmed:?}")),
        };
    }
    let rest = chars.as_str().trim();
    if rest.is_empty() {
        Ok((Some(first), None))
    } else {
        match rest.parse::<usize>() {
            Ok(n) if n > 0 => Ok((Some(first), Some(n))),
            _ => Err(format!("invalid count: {rest:?}")),
        }
    }
}

/// Resolve `[range]` (default: current cursor line, 0-based) and an optional
/// trailing `[count]` into the final `(start_row, end_row)` 0-based
/// inclusive span to operate on. When `count` is `Some`, it OVERRIDES the
/// span to start at the range's LAST line and cover `count` lines from
/// there (vim semantics, shared by `:d [count]` / `:y [count]` / `:j
/// [count]` — verified against nvim v0.12.4).
fn resolve_range_with_count<H: Host>(
    editor: &hjkl_engine::Editor<hjkl_buffer::View, H>,
    range: Option<LineRange>,
    count: Option<usize>,
) -> Option<(usize, usize)> {
    let total = editor.buffer().row_count();
    if total == 0 {
        return None;
    }
    let (start_row, end_row) = match range {
        Some(r) => {
            let s = r.start_one_based().saturating_sub(1);
            let e = (r.end_one_based().saturating_sub(1)).min(total.saturating_sub(1));
            (s, e)
        }
        None => {
            let row = editor.cursor().0;
            (row, row)
        }
    };
    if start_row > end_row {
        return None;
    }
    Some(match count {
        Some(n) => {
            let s = end_row;
            let e = s
                .saturating_add(n.saturating_sub(1))
                .min(total.saturating_sub(1));
            (s, e)
        }
        None => (start_row, end_row),
    })
}

// ---- yank --------------------------------------------------------------------

/// `:[range]y[ank] [{register}] [count]` — yank lines into a register
/// (linewise), without mutating the buffer or moving the cursor.
pub fn yank_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    let (reg, count) = match parse_reg_count(args) {
        Ok(rc) => rc,
        Err(e) => return Some(ExEffect::Error(e)),
    };
    let Some((yank_start, yank_end)) = resolve_range_with_count(editor, range, count) else {
        return Some(ExEffect::Ok);
    };

    let rope = editor.buffer().rope();
    let mut text = String::new();
    for row in yank_start..=yank_end {
        text.push_str(&hjkl_buffer::rope_line_str(&rope, row));
        text.push('\n');
    }
    drop(rope);

    editor.with_registers_mut(|r| r.record_yank(text, true, reg));

    Some(ExEffect::Ok)
}

// ---- join --------------------------------------------------------------------

/// `:[range]j[oin][!] [count]` — join lines (default: current + next line).
///
/// Without `!`: delegates to the same per-row join primitive as normal-mode
/// `J` (`Editor::join_line`), so the single-space-insertion /
/// leading-whitespace-stripping behavior is byte-for-byte identical.
///
/// With `!` (registered separately as `join!` / `j!`): `gJ` semantics — no
/// separating space, no leading-whitespace strip — via `Edit::JoinLines`
/// directly (which already implements exactly that; it's `with_space=true`
/// that doesn't strip leading whitespace and so can't stand in for real `J`).
///
/// Range / count resolution mirrors `:d [count]` (verified against nvim
/// v0.12.4): no range + no count joins the current + next line; a range with
/// no count joins every line in the range; an explicit trailing `[count]`
/// OVERRIDES the join to start at the range's LAST line and join `count`
/// total lines from there.
pub fn join_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    join_handler_inner(editor, args, range, false)
}

/// `:[range]j[oin]! [count]` — see [`join_handler`]; `raw = true` (gJ).
pub fn join_bang_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    join_handler_inner(editor, args, range, true)
}

fn join_handler_inner<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
    raw: bool,
) -> Option<ExEffect> {
    let total = editor.buffer().row_count();
    if total == 0 {
        return Some(ExEffect::Ok);
    }

    // Resolve range to 0-based inclusive rows; default = current cursor line.
    let (start_row, end_row) = match range {
        Some(r) => {
            let s = r.start_one_based().saturating_sub(1);
            let e = (r.end_one_based().saturating_sub(1)).min(total.saturating_sub(1));
            (s, e)
        }
        None => {
            let row = editor.cursor().0;
            (row, row)
        }
    };
    if start_row > end_row {
        return Some(ExEffect::Ok);
    }

    // Optional trailing [count]: overrides the join to start at the range's
    // LAST line and join `count` total lines (same start-from-range-end
    // rule as `:d [count]`).
    let trimmed = args.trim();
    let (join_start, total_lines) = if trimmed.is_empty() {
        (start_row, (end_row - start_row + 1).max(2))
    } else {
        match trimmed.parse::<usize>() {
            Ok(n) if n > 0 => (end_row, n),
            _ => return Some(ExEffect::Error(format!("invalid count: {trimmed:?}"))),
        }
    };

    editor.jump_cursor(join_start, 0);
    if raw {
        use hjkl_buffer::Edit;
        editor.push_undo();
        editor.mutate_edit(Edit::JoinLines {
            row: join_start,
            count: total_lines.saturating_sub(1),
            with_space: false,
        });
        editor.mark_content_dirty();
    } else {
        use hjkl_vim::VimEditorExt;
        editor.join_line(total_lines);
    }

    // `:j` (ex command) lands the cursor on the first non-blank of the
    // joined line — unlike normal-mode `J`/`gJ`, which park it on the join
    // point. `join_start` is unaffected by the join itself (it's always the
    // TOP row of the merge), so re-derive the column here.
    let joined_row = join_start.min(editor.buffer().row_count().saturating_sub(1));
    let line = hjkl_buffer::rope_line_str(&editor.buffer().rope(), joined_row);
    let first_non_blank = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    editor.jump_cursor(joined_row, first_non_blank);

    Some(ExEffect::Ok)
}

// ---- delete ----------------------------------------------------------------

/// `:[range]d` / `:[range]delete` — delete lines in range (default: cursor line).
///
/// `LineRange` is 1-based inclusive. Legacy `Range` (in hjkl-editor) is 0-based;
/// we convert here before mutating the buffer.
///
/// # B7: register + count args
///
/// `args` is `[{register}] [count]` (parsed by [`parse_reg_count`], same
/// grammar as `:y`). Plain `:d` writes the unnamed register `"` (linewise,
/// shifting the `"1`-`"9` ring — [`hjkl_engine::registers::Registers::record_delete`]
/// already does this when no register is named). `:d a` writes `"a`
/// instead. A trailing `[count]` OVERRIDES the range to delete `count`
/// lines starting at the range's LAST line (same start-from-range-end rule
/// as `:y [count]` / `:j [count]` — verified against nvim v0.12.4).
pub fn delete_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    use hjkl_buffer::{
        Edit,
        MotionKind,
        Position,
    };

    let (reg, count) = match parse_reg_count(args) {
        Ok(rc) => rc,
        Err(e) => return Some(ExEffect::Error(e)),
    };
    let Some((start_row, end_row)) = resolve_range_with_count(editor, range, count) else {
        return Some(ExEffect::Ok);
    };

    // Collect the removed text BEFORE mutating, for the register write.
    let rope = editor.buffer().rope();
    let mut removed = String::new();
    for row in start_row..=end_row {
        removed.push_str(&hjkl_buffer::rope_line_str(&rope, row));
        removed.push('\n');
    }
    drop(rope);
    editor.with_registers_mut(|r| r.record_delete(removed, true, reg));

    editor.push_undo();
    // Delete bottom-up so row indices stay valid as rows are removed.
    for row in (start_row..=end_row).rev() {
        if editor.buffer().row_count() == 1 {
            // Last remaining row: clear content rather than deleting the row.
            let line_chars = hjkl_buffer::rope_line_str(&editor.buffer().rope(), 0)
                .chars()
                .count();
            if line_chars > 0 {
                editor.mutate_edit(Edit::DeleteRange {
                    start: Position::new(0, 0),
                    end: Position::new(0, line_chars),
                    kind: MotionKind::Char,
                });
            }
            continue;
        }
        editor.mutate_edit(Edit::DeleteRange {
            start: Position::new(row, 0),
            end: Position::new(row, 0),
            kind: MotionKind::Line,
        });
    }
    editor.mark_content_dirty();
    Some(ExEffect::Ok)
}

/// `:[range]m {addr}` / `:move` — move the range to after line `addr`
/// (`0` = before the first line). Default range is the current line.
pub(super) fn move_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    line_relocate_handler(editor, args, range, false)
}

/// `:[range]t {addr}` / `:co` / `:copy` — copy the range to after line `addr`
/// (`0` = before the first line). Default range is the current line.
pub(super) fn copy_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    line_relocate_handler(editor, args, range, true)
}

/// Shared body for `:move` (`copy = false`) and `:copy` (`copy = true`).
fn line_relocate_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
    copy: bool,
) -> Option<ExEffect> {
    let dest = match crate::range::parse_dest_address(args, editor) {
        Ok(d) => d,
        Err(e) => return Some(ExEffect::Error(e)),
    };

    let rope = editor.buffer().rope();
    let mut all_lines: Vec<String> = (0..rope.len_lines())
        .map(|i| hjkl_buffer::rope_line_str(&rope, i))
        .collect();
    drop(rope);
    let content_rows = editor.buffer().row_count();
    if content_rows == 0 {
        return Some(ExEffect::Ok);
    }

    // Source range (1-based inclusive); default to the current line.
    let (s, e) = match range {
        Some(r) => (
            r.start_one_based().max(1),
            r.end_one_based().min(content_rows),
        ),
        None => {
            let cur = editor.cursor().0 + 1;
            (cur, cur)
        }
    };
    if s > e || e > all_lines.len() {
        return Some(ExEffect::Ok);
    }

    // vim (E134) rejects moving a range strictly *into* itself: the
    // destination line lies in `[s, e-1]`. `dest == e` ("move to after the
    // last source line") and `dest == s-1` ("move to before the first") are
    // legal no-ops in vim — e.g. `:1,3m3` — so only reject the inner range.
    if !copy && dest >= s && dest < e {
        return Some(ExEffect::Error("cannot move lines into themselves".into()));
    }

    let block: Vec<String> = all_lines[(s - 1)..=(e - 1)].to_vec();
    let removed = e - s + 1;

    let cursor_row = if copy {
        // Insert a clone after `dest` (0 = top).
        let insert_at = dest.min(all_lines.len());
        for (i, line) in block.iter().enumerate() {
            all_lines.insert(insert_at + i, line.clone());
        }
        insert_at + block.len() - 1
    } else {
        // Remove the source block, then insert after the (shift-adjusted) dest.
        all_lines.drain((s - 1)..=(e - 1));
        let insert_at = if dest == 0 {
            0
        } else if dest < s {
            dest
        } else {
            dest - removed
        };
        let insert_at = insert_at.min(all_lines.len());
        for (i, line) in block.iter().enumerate() {
            all_lines.insert(insert_at + i, line.clone());
        }
        insert_at + block.len() - 1
    };

    editor.push_undo();
    editor.restore(&all_lines, (cursor_row, 0));
    editor.mark_content_dirty();
    Some(ExEffect::Ok)
}

#[cfg(test)]
mod tests {
    use super::super::tests::dispatch;
    use super::*;
    use crate::range::LineRange;
    use crate::test_util::{
        buf_line,
        buf_lines,
        make_editor,
        make_editor_with_lines,
    };
    // ── delete_handler ───────────────────────────────────────────────────────

    #[test]
    fn delete_handler_default_range_deletes_cursor_line() {
        let mut ed = make_editor_with_lines(&["aaa", "bbb", "ccc"]);
        // Cursor at row 0 (default). Deletes line 1 (1-based).
        let result = delete_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Ok));
        let lines = buf_lines(&ed);
        assert!(
            !lines.contains(&"aaa".to_string()),
            "first line should be deleted: {lines:?}"
        );
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn delete_handler_explicit_range_deletes_lines() {
        let mut ed = make_editor_with_lines(&["l1", "l2", "l3", "l4"]);
        let range = LineRange::new(2, 3);
        let result = delete_handler(&mut ed, "", Some(range));
        assert_eq!(result, Some(ExEffect::Ok));
        let lines = buf_lines(&ed);
        assert_eq!(lines.len(), 2, "expected 2 remaining lines: {lines:?}");
        assert!(lines.contains(&"l1".to_string()));
        assert!(lines.contains(&"l4".to_string()));
    }

    #[test]
    fn delete_handler_single_line_buffer_clears_content() {
        let mut ed = make_editor_with_lines(&["only line"]);
        let result = delete_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Ok));
        // View keeps one empty line rather than zero rows.
        assert_eq!(ed.buffer().row_count(), 1);
        assert_eq!(buf_line(&ed, 0), "");
    }

    #[test]
    fn delete_handler_empty_buffer_returns_ok() {
        let mut ed = make_editor();
        let result = delete_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Ok));
    }

    // ── V2: `;` range separator (end-to-end via try_dispatch) ────────────────
    //
    // `;` moves the cursor to the first resolved address before the second
    // address resolves; `,` resolves both from the original cursor. Scope is
    // two-address (one separator), matching the pre-existing `,` grammar —
    // chaining (`a;b;c`) is intentionally NOT supported (see `parse_range`).
    // Every expected value below was verified against real nvim v0.12.4 with
    // `nvim --headless --clean -n <file> -c '<cmds>' -c 'wq'`.

    #[test]
    fn semicolon_search_range_moves_cursor_between_addresses() {
        // nvim-verified: `:/foo/;/foo/d` on this buffer → "aaa\nccc\n".
        // `;` moves the cursor to the first `/foo/` (row 1), so the second
        // `/foo/` searches strictly below it and lands on row 3 → delete 1-3.
        let mut ed = make_editor_with_lines(&["aaa", "foo", "bbb", "foo", "ccc"]);
        assert_eq!(dispatch(&mut ed, "/foo/;/foo/d"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["aaa", "ccc"]);
    }

    #[test]
    fn comma_search_range_resolves_both_from_original_cursor() {
        // nvim-verified: `:/foo/,/foo/d` on the same buffer → "aaa\nbbb\nfoo\nccc\n".
        // Both `/foo/` resolve from the ORIGINAL cursor (row 0) to the SAME
        // first foo (row 1); only row 1 is deleted. Regression guard: `,`
        // must be completely unchanged by the `;` support.
        let mut ed = make_editor_with_lines(&["aaa", "foo", "bbb", "foo", "ccc"]);
        assert_eq!(dispatch(&mut ed, "/foo/,/foo/d"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["aaa", "bbb", "foo", "ccc"]);
    }

    #[test]
    fn semicolon_relative_end_address_uses_first_address_row() {
        // nvim-verified: `:2;+2d` → "l1\nl5\n" (cursor moves to row 2, `+2` = 4,
        // range 2-4 deleted).
        let mut ed = make_editor_with_lines(&["l1", "l2", "l3", "l4", "l5"]);
        assert_eq!(dispatch(&mut ed, "2;+2d"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["l1", "l5"]);
    }

    #[test]
    fn comma_relative_end_address_uses_original_cursor() {
        // nvim-verified: `:2,+2d` → "l1\nl4\nl5\n". `+2` is relative to the
        // ORIGINAL cursor (row 0 → line 1), so `+2` = 3, range 2-3 deleted.
        // Distinguishes `;` (deletes 2-4) from `,` (deletes 2-3) cleanly.
        let mut ed = make_editor_with_lines(&["l1", "l2", "l3", "l4", "l5"]);
        assert_eq!(dispatch(&mut ed, "2,+2d"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["l1", "l4", "l5"]);
    }

    // ── put_handler ──────────────────────────────────────────────────────────

    #[test]
    fn put_handler_no_args_uses_unnamed_register() {
        let mut ed = make_editor();
        let result = put_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::PutRegister {
                reg: '"',
                above: false,
                target_line: None,
            })
        );
    }

    #[test]
    fn put_handler_with_reg_uses_given_register() {
        let mut ed = make_editor();
        let result = put_handler(&mut ed, "a", None);
        assert_eq!(
            result,
            Some(ExEffect::PutRegister {
                reg: 'a',
                above: false,
                target_line: None,
            })
        );
    }

    #[test]
    fn put_above_handler_no_args_uses_unnamed_register() {
        let mut ed = make_editor();
        let result = put_above_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::PutRegister {
                reg: '"',
                above: true,
                target_line: None,
            })
        );
    }

    #[test]
    fn put_handler_percent_register() {
        let mut ed = make_editor();
        let result = put_handler(&mut ed, "%", None);
        assert_eq!(
            result,
            Some(ExEffect::PutRegister {
                reg: '%',
                above: false,
                target_line: None,
            })
        );
    }

    #[test]
    fn put_handler_with_range_resolves_target_line() {
        let mut ed = make_editor();
        let result = put_handler(&mut ed, "", Some(LineRange::single(2)));
        assert_eq!(
            result,
            Some(ExEffect::PutRegister {
                reg: '"',
                above: false,
                target_line: Some(2),
            })
        );
    }

    #[test]
    fn put_above_handler_with_range_resolves_target_line() {
        let mut ed = make_editor();
        let result = put_above_handler(&mut ed, "", Some(LineRange::single(3)));
        assert_eq!(
            result,
            Some(ExEffect::PutRegister {
                reg: '"',
                above: true,
                target_line: Some(3),
            })
        );
    }

    #[test]
    fn delete_past_eof_errors_e16_and_deletes_nothing() {
        // nvim parity (verified against nvim 0.12.4): `:5d` on a 3-line
        // buffer errors E16 and deletes nothing — it must not silently
        // clamp to the last line and delete it.
        let mut ed = make_editor_with_lines(&["a", "b", "c"]);
        let result = dispatch(&mut ed, "5d");
        assert!(
            matches!(result, Some(ExEffect::Error(ref e)) if e.contains("E16")),
            "expected E16, got: {result:?}"
        );
        assert_eq!(buf_lines(&ed), vec!["a", "b", "c"]);
    }

    #[test]
    fn delete_in_range_still_deletes() {
        // The E16 gate must not break legitimate deletes.
        let mut ed = make_editor_with_lines(&["a", "b", "c"]);
        assert_eq!(dispatch(&mut ed, "2d"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["a", "c"]);
    }
}
