//! Inner/around text-object (`iw`, `aw`, quotes, brackets, tags, sentences, paragraphs) tests.

use super::harness::*;

#[test]
fn di_quote_deletes_content() {
    let mut e = editor_with("foo \"bar\" baz");
    e.jump_cursor(0, 6); // inside quotes
    run_keys(&mut e, "di\"");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "foo \"\" baz"
    );
}

#[test]
fn da_quote_deletes_with_quotes() {
    // `da"` eats the trailing space after the closing quote so the
    // result matches vim's "around" text-object whitespace rule.
    let mut e = editor_with("foo \"bar\" baz");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "da\"");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo baz");
}

#[test]
fn ci_paren_deletes_and_inserts() {
    let mut e = editor_with("fn(a, b, c)");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "ci(");
    assert_eq!(e.vim_mode(), VimMode::Insert);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fn()");
}

#[test]
fn diw_deletes_inner_word() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "diw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " world");
}

#[test]
fn daw_deletes_word_with_trailing_space() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "daw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "world");
}

#[test]
fn daw_on_whitespace_eats_following_word() {
    // `aw` on whitespace = the whitespace run plus the following word.
    let mut e = editor_with("foo   bar");
    run_keys(&mut e, "3l");
    run_keys(&mut e, "daw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo");
}

#[test]
fn d2iw_deletes_word_and_following_space() {
    // `2iw` = two inner-word runs: the word plus the following whitespace run.
    let mut e = editor_with("foo bar baz");
    run_keys(&mut e, "d2iw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "bar baz");
}

#[test]
fn d2aw_deletes_two_words() {
    // `2aw` = two words plus their trailing whitespace.
    let mut e = editor_with("foo bar baz");
    run_keys(&mut e, "d2aw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "baz");
}

#[test]
fn d2ip_spans_paragraph_and_gap() {
    // `2ip` = the paragraph plus the following blank-line block.
    let mut e = editor_with("a\nb\n\nc\nd");
    run_keys(&mut e, "d2ip");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "c");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "d");
}

#[test]
fn dap_deletes_paragraph() {
    let mut e = editor_with("a\nb\n\nc\nd");
    run_keys(&mut e, "dap");
    assert_eq!(
        Some(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0).as_str()),
        Some("c")
    );
}

#[test]
fn dit_deletes_inner_tag_content() {
    let mut e = editor_with("<b>hello</b>");
    // Cursor on `e`.
    e.jump_cursor(0, 4);
    run_keys(&mut e, "dit");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "<b></b>");
}

#[test]
fn dat_deletes_around_tag() {
    let mut e = editor_with("hi <b>foo</b> bye");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "dat");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hi  bye");
}

#[test]
fn dit_picks_innermost_tag() {
    let mut e = editor_with("<a><b>x</b></a>");
    // Cursor on `x`.
    e.jump_cursor(0, 6);
    run_keys(&mut e, "dit");
    // Inner of <b> is removed; <a> wrapping stays.
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "<a><b></b></a>"
    );
}

#[test]
fn dat_innermost_tag_pair() {
    let mut e = editor_with("<a><b>x</b></a>");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "dat");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "<a></a>");
}

#[test]
fn dit_outside_any_tag_no_op() {
    let mut e = editor_with("plain text");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "dit");
    // No tag pair surrounds the cursor — buffer unchanged.
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "plain text"
    );
}

#[test]
fn cit_changes_inner_tag_content() {
    let mut e = editor_with("<b>hello</b>");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "citNEW<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "<b>NEW</b>"
    );
}

#[test]
fn cat_changes_around_tag() {
    let mut e = editor_with("hi <b>foo</b> bye");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "catBAR<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "hi BAR bye"
    );
}

#[test]
fn yit_yanks_inner_tag_content() {
    let mut e = editor_with("<b>hello</b>");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "yit");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "hello"
    );
}

#[test]
fn yat_yanks_full_tag_pair() {
    let mut e = editor_with("hi <b>foo</b> bye");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "yat");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "<b>foo</b>"
    );
}

#[test]
fn vit_visually_selects_inner_tag() {
    let mut e = editor_with("<b>hello</b>");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "vit");
    assert_eq!(e.vim_mode(), VimMode::Visual);
    run_keys(&mut e, "y");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "hello"
    );
}

#[test]
fn vat_visually_selects_around_tag() {
    let mut e = editor_with("x<b>foo</b>y");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "vat");
    assert_eq!(e.vim_mode(), VimMode::Visual);
    run_keys(&mut e, "y");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "<b>foo</b>"
    );
}

// ─── Text-object coverage (d operator, inner + around) ───────────

#[test]
#[allow(non_snake_case)]
fn diW_deletes_inner_big_word() {
    let mut e = editor_with("foo.bar baz");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "diW");
    // Big word treats `foo.bar` as one token.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " baz");
}

#[test]
#[allow(non_snake_case)]
fn daW_deletes_around_big_word() {
    let mut e = editor_with("foo.bar baz");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "daW");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "baz");
}

#[test]
fn di_double_quote_deletes_inside() {
    let mut e = editor_with("a \"hello\" b");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "di\"");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "a \"\" b"
    );
}

#[test]
fn da_double_quote_deletes_around() {
    // `da"` eats the trailing space — matches vim's around-whitespace rule.
    let mut e = editor_with("a \"hello\" b");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "da\"");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a b");
}

#[test]
fn di_single_quote_deletes_inside() {
    let mut e = editor_with("x 'foo' y");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "di'");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x '' y");
}

#[test]
fn da_single_quote_deletes_around() {
    // `da'` eats the trailing space — matches vim's around-whitespace rule.
    let mut e = editor_with("x 'foo' y");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "da'");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x y");
}

#[test]
fn di_backtick_deletes_inside() {
    let mut e = editor_with("p `q` r");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "di`");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "p `` r");
}

#[test]
fn da_backtick_deletes_around() {
    // `da`` eats the trailing space — matches vim's around-whitespace rule.
    let mut e = editor_with("p `q` r");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "da`");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "p r");
}

#[test]
fn di_paren_deletes_inside() {
    let mut e = editor_with("f(arg)");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "di(");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "f()");
}

#[test]
fn di_paren_alias_b_works() {
    let mut e = editor_with("f(arg)");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "dib");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "f()");
}

#[test]
fn di_bracket_deletes_inside() {
    let mut e = editor_with("a[b,c]d");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "di[");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a[]d");
}

#[test]
fn da_bracket_deletes_around() {
    let mut e = editor_with("a[b,c]d");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "da[");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ad");
}

#[test]
fn di_brace_deletes_inside() {
    let mut e = editor_with("x{y}z");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "di{");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x{}z");
}

#[test]
fn da_brace_deletes_around() {
    let mut e = editor_with("x{y}z");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "da{");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "xz");
}

#[test]
fn di_brace_alias_capital_b_works() {
    let mut e = editor_with("x{y}z");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "diB");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x{}z");
}

#[test]
fn di_angle_deletes_inside() {
    let mut e = editor_with("p<q>r");
    e.jump_cursor(0, 2);
    // `<lt>` so run_keys doesn't treat `<` as the start of a special-key tag.
    run_keys(&mut e, "di<lt>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "p<>r");
}

#[test]
fn da_angle_deletes_around() {
    let mut e = editor_with("p<q>r");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "da<lt>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "pr");
}

#[test]
fn dip_deletes_inner_paragraph() {
    let mut e = editor_with("a\nb\nc\n\nd");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "dip");
    // Inner paragraph (rows 0..=2) drops; the trailing blank
    // separator + remaining paragraph stay.
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        vec!["".to_string(), "d".into()]
    );
}

// ─── Operator pipeline spot checks (non-tag text objects) ───────

#[test]
fn dis_deletes_inner_sentence() {
    let mut e = editor_with("First one. Second one. Third one.");
    e.jump_cursor(0, 13);
    run_keys(&mut e, "dis");
    // Removed "Second one." inclusive of its terminator.
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "First one.  Third one."
    );
}

#[test]
fn das_deletes_around_sentence_with_trailing_space() {
    let mut e = editor_with("Alpha. Beta. Gamma.");
    e.jump_cursor(0, 8);
    run_keys(&mut e, "das");
    // `as` swallows the trailing whitespace before the next
    // sentence — exactly one space here.
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "Alpha. Gamma."
    );
}

#[test]
fn dis_handles_double_terminator() {
    let mut e = editor_with("Wow!? Next.");
    e.jump_cursor(0, 1);
    run_keys(&mut e, "dis");
    // Run of `!?` collapses into one boundary; sentence body
    // including both terminators is removed.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " Next.");
}

#[test]
fn dis_first_sentence_from_cursor_at_zero() {
    let mut e = editor_with("Alpha. Beta.");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "dis");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " Beta.");
}

#[test]
fn yis_yanks_inner_sentence() {
    let mut e = editor_with("Hello world. Bye.");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "yis");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "Hello world."
    );
}

#[test]
fn vis_visually_selects_inner_sentence() {
    let mut e = editor_with("First. Second.");
    e.jump_cursor(0, 1);
    run_keys(&mut e, "vis");
    assert_eq!(e.vim_mode(), VimMode::Visual);
    run_keys(&mut e, "y");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "First."
    );
}

#[test]
fn ciw_changes_inner_word() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 1);
    run_keys(&mut e, "ciwHEY<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "HEY world"
    );
}

#[test]
fn yiw_yanks_inner_word() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 1);
    run_keys(&mut e, "yiw");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "hello"
    );
}

#[test]
fn viw_selects_inner_word() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "viw");
    assert_eq!(e.vim_mode(), VimMode::Visual);
    run_keys(&mut e, "y");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "hello"
    );
}

#[test]
fn ci_paren_changes_inside() {
    let mut e = editor_with("f(old)");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "ci(NEW<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "f(NEW)");
}

#[test]
fn yi_double_quote_yanks_inside() {
    let mut e = editor_with("say \"hi there\" then");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "yi\"");
    assert_eq!(
        e.with_registers(|r| r.read('"').unwrap().text.clone()),
        "hi there"
    );
}

#[test]
fn vap_visual_selects_around_paragraph() {
    let mut e = editor_with("a\nb\n\nc");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "vap");
    assert_eq!(e.vim_mode(), VimMode::VisualLine);
    run_keys(&mut e, "y");
    // Linewise yank includes the paragraph rows + trailing blank.
    let text = e.with_registers(|r| r.read('"').unwrap().text.clone());
    assert!(text.starts_with("a\nb"));
}

#[test]
fn di_single_quote() {
    let mut e = editor_with("say 'hello world' now");
    e.jump_cursor(0, 7);
    run_keys(&mut e, "di'");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "say '' now"
    );
}

#[test]
fn da_single_quote() {
    // `da'` eats the trailing space — matches vim's around-whitespace rule.
    let mut e = editor_with("say 'hello' now");
    e.jump_cursor(0, 7);
    run_keys(&mut e, "da'");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "say now");
}

#[test]
fn di_backtick() {
    let mut e = editor_with("say `hi` now");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "di`");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "say `` now"
    );
}

#[test]
fn di_brace() {
    let mut e = editor_with("fn { a; b; c }");
    e.jump_cursor(0, 7);
    run_keys(&mut e, "di{");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fn {}");
}

#[test]
fn di_bracket() {
    let mut e = editor_with("arr[1, 2, 3]");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "di[");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "arr[]");
}

#[test]
fn dab_deletes_around_paren() {
    let mut e = editor_with("fn(a, b) + 1");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "dab");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fn + 1");
}

#[test]
fn da_big_b_deletes_around_brace() {
    let mut e = editor_with("x = {a: 1}");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "daB");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x = ");
}

#[test]
fn di_big_w_deletes_bigword() {
    let mut e = editor_with("foo-bar baz");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "diW");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " baz");
}

#[test]
fn visual_select_inner_word() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "viw");
    assert_eq!(e.vim_mode(), VimMode::Visual);
    run_keys(&mut e, "y");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("hello"));
}

#[test]
fn visual_select_inner_quote() {
    let mut e = editor_with("foo \"bar\" baz");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "vi\"");
    run_keys(&mut e, "y");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("bar"));
}

#[test]
fn visual_select_inner_paren() {
    let mut e = editor_with("fn(a, b)");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "vi(");
    run_keys(&mut e, "y");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("a, b"));
}

#[test]
fn visual_select_outer_brace() {
    let mut e = editor_with("{x}");
    e.jump_cursor(0, 1);
    run_keys(&mut e, "va{");
    run_keys(&mut e, "y");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("{x}"));
}

#[test]
fn ci_paren_forward_scans_when_cursor_before_pair() {
    // targets.vim-style: cursor at start of `foo`, ci( jumps to next
    // `(...)` pair on the same line and replaces the contents.
    let mut e = editor_with("foo(bar)");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "ci(NEW<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "foo(NEW)"
    );
}

#[test]
fn ci_paren_forward_scans_across_lines() {
    let mut e = editor_with("first\nfoo(bar)\nlast");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "ci(NEW<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "foo(NEW)"
    );
}

#[test]
fn ci_brace_forward_scans_when_cursor_before_pair() {
    let mut e = editor_with("let x = {y};");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "ci{NEW<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "let x = {NEW};"
    );
}

#[test]
fn cit_fails_when_cursor_before_tag() {
    // Cursor at column 0 (before `<b>`): unlike the bracket objects, vim's
    // tag object does not scan forward, so `cit` fails and stays in Normal
    // mode with the buffer untouched (nvim 0.12.5).
    let mut e = editor_with("text <b>hello</b> rest");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "cit");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "text <b>hello</b> rest"
    );
    assert_eq!(e.vim_mode(), VimMode::Normal);
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn dat_fails_when_cursor_before_tag() {
    let mut e = editor_with("text <b>hello</b> rest");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "dat");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "text <b>hello</b> rest"
    );
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn ci_paren_still_works_when_cursor_inside() {
    // Regression: forward-scan fallback must not break the
    // canonical "cursor inside the pair" case.
    let mut e = editor_with("fn(a, b)");
    e.jump_cursor(0, 4);
    run_keys(&mut e, "ci(NEW<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fn(NEW)");
}

#[test]
fn caw_changes_word_with_trailing_space() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "cawfoo<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "fooworld"
    );
}

// Fix #6: da" eats trailing whitespace when present.
#[test]
fn da_doublequote_eats_trailing_whitespace() {
    let mut e = editor_with("say \"hello\" there\n");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "da\"");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "say there"
    );
    assert_eq!(e.cursor().1, 4, "cursor should be at col 4 after da\"");
}

// Fix #7: daB cursor off-by-one — clamp to new last col.
#[test]
fn dab_cursor_col_clamped_after_delete() {
    let mut e = editor_with("fn x() {\n    body\n}\n");
    e.jump_cursor(1, 4);
    run_keys(&mut e, "daB");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fn x() ");
    assert_eq!(
        e.cursor(),
        (0, 6),
        "daB should leave cursor at col 6, not 7"
    );
}

// Fix #8: diB preserves surrounding newlines on multi-line block.
#[test]
fn dib_preserves_surrounding_newlines() {
    let mut e = editor_with("{\n    body\n}\n");
    e.jump_cursor(1, 4);
    run_keys(&mut e, "diB");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "{");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "}");
    assert_eq!(e.cursor().0, 1, "cursor should be on the '}}' line");
}
