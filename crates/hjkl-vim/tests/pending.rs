use hjkl_vim::{
    EngineCmd,
    Key,
    OperatorKind,
    Outcome,
    PendingState,
    pending::step,
};

#[test]
fn replace_happy_path_commits_char() {
    let state = PendingState::Replace { count: 1 };
    let outcome = step(state, Key::Char('X'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::ReplaceChar { ch: 'X', count: 1 })
    );
}

#[test]
fn replace_esc_cancels() {
    let state = PendingState::Replace { count: 3 };
    let outcome = step(state, Key::Esc);
    assert_eq!(outcome, Outcome::Cancel);
}

#[test]
fn replace_preserves_count() {
    let state = PendingState::Replace { count: 5 };
    let outcome = step(state, Key::Char('Z'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::ReplaceChar { ch: 'Z', count: 5 })
    );
}

#[test]
fn replace_enter_becomes_newline() {
    let state = PendingState::Replace { count: 1 };
    let outcome = step(state, Key::Enter);
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::ReplaceChar { ch: '\n', count: 1 })
    );
}

#[test]
fn replace_backspace_cancels() {
    let state = PendingState::Replace { count: 2 };
    let outcome = step(state, Key::Backspace);
    assert_eq!(outcome, Outcome::Cancel);
}

#[test]
fn replace_tab_commits_a_tab() {
    let state = PendingState::Replace { count: 1 };
    let outcome = step(state, Key::Tab);
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::ReplaceChar { ch: '\t', count: 1 })
    );
}

// ── Find (f/F/t/T) tests ──────────────────────────────────────────────────

#[test]
fn find_forward_inclusive_commits() {
    // f<x> — forward, inclusive (f)
    let state = PendingState::Find {
        count: 1,
        forward: true,
        till: false,
    };
    let outcome = step(state, Key::Char('x'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::FindChar {
            ch: 'x',
            forward: true,
            till: false,
            count: 1
        })
    );
}

#[test]
fn find_backward_inclusive_commits() {
    // F<x> — backward, inclusive (F)
    let state = PendingState::Find {
        count: 1,
        forward: false,
        till: false,
    };
    let outcome = step(state, Key::Char('x'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::FindChar {
            ch: 'x',
            forward: false,
            till: false,
            count: 1
        })
    );
}

#[test]
fn find_forward_till_commits() {
    // t<x> — forward, till (t)
    let state = PendingState::Find {
        count: 2,
        forward: true,
        till: true,
    };
    let outcome = step(state, Key::Char('y'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::FindChar {
            ch: 'y',
            forward: true,
            till: true,
            count: 2
        })
    );
}

#[test]
fn find_backward_till_commits() {
    // T<x> — backward, till (T)
    let state = PendingState::Find {
        count: 3,
        forward: false,
        till: true,
    };
    let outcome = step(state, Key::Char('z'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::FindChar {
            ch: 'z',
            forward: false,
            till: true,
            count: 3
        })
    );
}

#[test]
fn find_esc_cancels() {
    let state = PendingState::Find {
        count: 1,
        forward: true,
        till: false,
    };
    let outcome = step(state, Key::Esc);
    assert_eq!(outcome, Outcome::Cancel);
}

#[test]
fn find_preserves_count() {
    let state = PendingState::Find {
        count: 7,
        forward: true,
        till: false,
    };
    let outcome = step(state, Key::Char('a'));
    assert_eq!(
        outcome,
        Outcome::Commit(EngineCmd::FindChar {
            ch: 'a',
            forward: true,
            till: false,
            count: 7
        })
    );
}

#[test]
fn find_enter_cancels() {
    // Non-char key (Enter) cancels find pending.
    let state = PendingState::Find {
        count: 1,
        forward: true,
        till: false,
    };
    let outcome = step(state, Key::Enter);
    assert_eq!(outcome, Outcome::Cancel);
}

// ── AutoIndent (=) operator pending tests ────────────────────────────────────

fn after_auto_indent(count1: usize) -> PendingState {
    PendingState::AfterOp {
        op: OperatorKind::AutoIndent,
        count1,
        inner_count: 0,
    }
}

#[test]
fn op_auto_indent_then_equal_commits_double() {
    // `==` → AfterOp{AutoIndent} + '=' → ApplyOpDouble (reindent current line)
    let state = after_auto_indent(1);
    assert_eq!(
        step(state, Key::Char('=')),
        Outcome::Commit(EngineCmd::ApplyOpDouble {
            op: OperatorKind::AutoIndent,
            total_count: 1,
        })
    );
}

#[test]
fn op_auto_indent_then_motion_commits_motion() {
    // `=j` → AfterOp{AutoIndent} + 'j' → ApplyOpMotion
    let state = after_auto_indent(1);
    assert_eq!(
        step(state, Key::Char('j')),
        Outcome::Commit(EngineCmd::ApplyOpMotion {
            op: OperatorKind::AutoIndent,
            motion_key: 'j',
            total_count: 1,
        })
    );
}

// ── Keys with modifiers and cursor keys ───────────────────────────────────

/// One of each state that takes a key.
fn states() -> [PendingState; 16] {
    let op = OperatorKind::Delete;
    [
        PendingState::Replace { count: 2 },
        PendingState::Find {
            count: 2,
            forward: true,
            till: false,
        },
        PendingState::AfterG { count: 2 },
        PendingState::AfterZ { count: 2 },
        PendingState::AfterOp {
            op,
            count1: 2,
            inner_count: 3,
        },
        PendingState::OpFind {
            op,
            total_count: 2,
            forward: true,
            till: false,
        },
        PendingState::OpTextObj {
            op,
            total_count: 2,
            inner: true,
        },
        PendingState::OpG { op, total_count: 2 },
        PendingState::OpMark { op, linewise: true },
        PendingState::SelectRegister,
        PendingState::SetMark,
        PendingState::GotoMarkLine,
        PendingState::GotoMarkChar,
        PendingState::RecordMacroTarget,
        PendingState::PlayMacroTarget { count: 2 },
        PendingState::Find {
            count: 1,
            forward: false,
            till: true,
        },
    ]
}

#[test]
fn a_function_key_cancels_every_state() {
    for state in states() {
        assert_eq!(step(state, Key::Other), Outcome::Cancel, "{state:?}");
    }
}

#[test]
fn a_control_key_never_commits_its_letter() {
    for state in states() {
        for c in ['d', 'g', 'r', 'x'] {
            let outcome = step(state, Key::Ctrl(c));
            let Outcome::Commit(cmd) = &outcome else {
                assert_eq!(outcome, Outcome::Cancel, "{state:?} <C-{c}>");
                continue;
            };
            // `r`, `f` and `df` take the control character; `g<C-x>` is the
            // increment.
            let ch = match *cmd {
                EngineCmd::ReplaceChar { ch, .. }
                | EngineCmd::FindChar { ch, .. }
                | EngineCmd::ApplyOpFind { ch, .. }
                | EngineCmd::AfterGChord { ch, .. } => ch,
                _ => panic!("{state:?} <C-{c}> committed {cmd:?}"),
            };
            assert!(ch.is_control(), "{state:?} <C-{c}> committed {ch:?}");
        }
    }
}

#[test]
fn literal_digraph_and_interrupt_keys_cancel_replace_and_find() {
    for c in ['c', 'k', 'q', 'v', '['] {
        for state in [states()[0], states()[1], states()[5]] {
            assert_eq!(step(state, Key::Ctrl(c)), Outcome::Cancel, "{c}");
        }
    }
}

#[test]
fn an_arrow_is_a_motion_only_where_vim_has_one() {
    for state in states() {
        let outcome = step(state, Key::Left);
        let moves = matches!(
            state,
            PendingState::AfterOp { .. } | PendingState::AfterZ { .. }
        );
        assert_eq!(outcome != Outcome::Cancel, moves, "{state:?}");
    }
}

#[test]
fn an_operator_takes_a_cursor_key_as_its_motion() {
    for (key, motion_key) in [
        (Key::Left, 'h'),
        (Key::Right, 'l'),
        (Key::Up, 'k'),
        (Key::Down, 'j'),
        (Key::Home, '0'),
        (Key::End, '$'),
        (Key::Enter, '+'),
        (Key::Backspace, '\u{8}'),
        (Key::Ctrl('h'), '\u{8}'),
        (Key::Ctrl('n'), 'j'),
        (Key::Ctrl('p'), 'k'),
        (Key::ShiftLeft, 'b'),
        (Key::ShiftRight, 'w'),
        (Key::CtrlLeft, 'B'),
        (Key::CtrlRight, 'W'),
    ] {
        assert_eq!(
            step(states()[4], key),
            Outcome::Commit(EngineCmd::ApplyOpMotion {
                op: OperatorKind::Delete,
                motion_key,
                total_count: 6,
            }),
            "{key:?}"
        );
    }
    assert_eq!(
        step(states()[4], Key::CtrlHome),
        Outcome::Commit(EngineCmd::ApplyOpG {
            op: OperatorKind::Delete,
            ch: 'g',
            total_count: 6,
        })
    );
}

fn replaced(ch: char) -> Outcome {
    Outcome::Commit(EngineCmd::ReplaceChar { ch, count: 2 })
}

#[test]
fn an_upper_case_ctrl_letter_acts_as_the_lower_case_one() {
    let replace = states()[0];
    assert_eq!(step(replace, Key::Ctrl('M')), replaced('\n'));
    assert_eq!(step(replace, Key::Ctrl('X')), replaced('\u{18}'));
    assert_eq!(step(replace, Key::Ctrl('E')), Outcome::Cancel);
    for (upper, lower) in [('A', 'a'), ('X', 'x')] {
        let g = states()[2];
        assert_eq!(step(g, Key::Ctrl(upper)), step(g, Key::Ctrl(lower)));
    }
    let op = states()[4];
    assert_eq!(step(op, Key::Ctrl('H')), step(op, Key::Ctrl('h')));
    assert_eq!(step(op, Key::Ctrl('J')), Outcome::Cancel);
}

#[test]
fn a_shifted_enter_breaks_a_line_and_is_no_motion() {
    assert_eq!(step(states()[0], Key::ModifiedEnter), replaced('\n'));
    assert_eq!(step(states()[4], Key::ModifiedEnter), Outcome::Cancel);
}

#[test]
fn ctrl_space_is_a_space_to_r_and_a_word_to_an_operator() {
    assert_eq!(step(states()[0], Key::Ctrl(' ')), replaced(' '));
    assert_eq!(
        step(states()[4], Key::Ctrl(' ')),
        Outcome::Commit(EngineCmd::ApplyOpMotion {
            op: OperatorKind::Delete,
            motion_key: 'W',
            total_count: 6,
        })
    );
}

#[test]
fn ctrl_on_a_key_with_no_control_character_gives_the_key() {
    for (key, ch) in [('1', '1'), ('/', '/'), ('6', '\u{1e}'), (']', '\u{1d}')] {
        assert_eq!(step(states()[0], Key::Ctrl(key)), replaced(ch), "{key}");
    }
    assert_eq!(step(states()[0], Key::Ctrl('@')), Outcome::Cancel);
}

#[test]
fn g_takes_no_shifted_home_or_end() {
    for key in [Key::ShiftHome, Key::ShiftEnd] {
        assert_eq!(step(states()[2], key), Outcome::Cancel);
        assert_eq!(step(states()[7], key), Outcome::Cancel);
    }
}

#[test]
fn an_operator_with_no_motion_for_the_character_cancels() {
    assert_eq!(step(states()[4], Key::Char('z')), Outcome::Cancel);
}

#[test]
fn alt_is_dropped_only_where_a_chord_takes_a_name() {
    assert_eq!(
        step(PendingState::SetMark, Key::Alt('a')),
        Outcome::Commit(EngineCmd::SetMark { ch: 'a' })
    );
    for state in [states()[2], states()[3], states()[4], states()[7]] {
        assert_eq!(step(state, Key::Alt('w')), Outcome::Cancel, "{state:?}");
    }
}

#[test]
fn an_engine_input_keeps_its_modifiers() {
    use hjkl_engine::{
        Input,
        Key as Code,
    };
    let input = |key, ctrl, alt, shift| Input {
        key,
        ctrl,
        alt,
        shift,
    };
    for (given, want) in [
        (input(Code::Char('x'), false, false, true), Key::Char('x')),
        (input(Code::Char('x'), true, false, false), Key::Ctrl('x')),
        (input(Code::Char('x'), false, true, false), Key::Alt('x')),
        (input(Code::Char('x'), true, true, false), Key::Other),
        (input(Code::Left, false, false, false), Key::Left),
        (input(Code::Left, false, false, true), Key::ShiftLeft),
        (input(Code::Left, true, false, false), Key::CtrlLeft),
        (input(Code::Home, true, false, false), Key::CtrlHome),
        (input(Code::End, true, false, false), Key::Other),
        (input(Code::Home, false, false, true), Key::ShiftHome),
        (input(Code::Enter, true, false, false), Key::Enter),
        (input(Code::Enter, false, false, true), Key::ModifiedEnter),
        (input(Code::Enter, false, true, false), Key::ModifiedEnter),
        (input(Code::Char(' '), true, false, false), Key::Ctrl(' ')),
        (input(Code::PageDown, false, false, false), Key::Other),
        (input(Code::Null, false, false, false), Key::Other),
    ] {
        assert_eq!(Key::from(given), want, "{given:?}");
    }
}
