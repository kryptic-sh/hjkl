//! Built-in ex-command registration table.

use super::{
    abbrev::{
        abbreviate_handler,
        abclear_handler,
        cabbrev_handler,
        cabclear_handler,
        cnoreabbrev_handler,
        cunabbrev_handler,
        iabbrev_handler,
        iabclear_handler,
        inoreabbrev_handler,
        iunabbrev_handler,
        noreabbrev_handler,
        unabbreviate_handler,
    },
    comment::{
        comment_handler,
        uncomment_handler,
    },
    files::{
        bdelete_force_handler,
        bdelete_handler,
        bwipeout_force_handler,
        bwipeout_handler,
        cd_handler,
        edit_force_handler,
        edit_handler,
        file_handler,
        pwd_handler,
        qall_force_handler,
        qall_handler,
        quit_force_handler,
        quit_handler,
        saveas_force_handler,
        saveas_handler,
        wall_force_handler,
        wall_handler,
        wq_force_handler,
        wq_handler,
        wqall_handler,
        write_force_handler,
        write_handler,
    },
    history::{
        earlier_handler,
        later_handler,
        redo_handler,
        undo_handler,
        undolist_handler,
    },
    info::{
        changes_handler,
        jumps_handler,
        marks_handler,
        registers_handler,
    },
    lines::{
        copy_handler,
        delete_handler,
        join_bang_handler,
        join_handler,
        move_handler,
        put_above_handler,
        put_handler,
        yank_handler,
    },
    normal::normal_handler,
    quickfix::{
        caddbuffer_handler,
        caddexpr_handler,
        caddfile_handler,
        cbuffer_handler,
        cc_handler,
        cclose_handler,
        cdo_handler,
        cexpr_handler,
        cfdo_handler,
        cfile_handler,
        cfirst_handler,
        cgetbuffer_handler,
        cgetexpr_handler,
        cgetfile_handler,
        clast_handler,
        cnewer_handler,
        cnext_handler,
        colder_handler,
        copen_handler,
        cprev_handler,
        cwindow_handler,
        diagnostics_handler,
        grep_handler,
        laddbuffer_handler,
        laddexpr_handler,
        laddfile_handler,
        lbuffer_handler,
        lclose_handler,
        ldiagnostics_handler,
        ldo_handler,
        lexpr_handler,
        lfdo_handler,
        lfile_handler,
        lfirst_handler,
        lgetbuffer_handler,
        lgetexpr_handler,
        lgetfile_handler,
        lgrep_handler,
        ll_handler,
        llast_handler,
        lmake_handler,
        lnewer_handler,
        lnext_handler,
        lolder_handler,
        lopen_handler,
        lprev_handler,
        lwindow_handler,
        make_handler,
    },
    read::read_handler,
    retab::{
        retab_bang_handler,
        retab_handler,
    },
    screen::{
        nohlsearch_handler,
        redraw_clear_handler,
        redraw_handler,
        syntax_handler,
    },
    set::set_handler,
    sort::sort_handler,
    substitute::substitute_handler,
    swap::{
        preserve_handler,
        recover_handler,
    },
};
use crate::registry::{
    ArgKind,
    ExCommand,
    Registry,
};
use hjkl_engine::Host;

// ---- folds / global / shell are in their own modules -----------------------
use crate::folds::{
    apply_fold_indent,
    apply_fold_syntax,
};
use crate::global::{
    global_match_handler,
    vglobal_handler,
};

// ---- registration ----------------------------------------------------------

/// Register all Phase 1 + Phase 2a built-in commands.
pub fn register_builtins<H: Host>(reg: &mut Registry<H>) {
    // `:quit` / `:q`
    reg.add(ExCommand {
        name: "quit",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 1,
        run: quit_handler::<H>,
    });

    // `:quit!` / `:q!`
    reg.add(ExCommand {
        name: "quit!",
        aliases: &["q!"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: quit_force_handler::<H>,
    });

    // `:write` / `:w`  (min_prefix=1, but `:wa` resolves to `:wall` not `:write`)
    reg.add(ExCommand {
        name: "write",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 1,
        run: write_handler::<H>,
    });

    // `:write!` / `:w!` — `min_prefix` keeps a shorter prefix on the form
    // without `!`
    reg.add(ExCommand {
        name: "write!",
        aliases: &["w!"],
        arg_kind: ArgKind::Path,
        min_prefix: 6,
        run: write_force_handler::<H>,
    });

    // `:wall` / `:wa`
    reg.add(ExCommand {
        name: "wall",
        aliases: &["wa"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: wall_handler::<H>,
    });

    // `:wall!` / `:wa!` — `min_prefix` keeps `:wal` resolving to `:wall`
    reg.add(ExCommand {
        name: "wall!",
        aliases: &["wa!"],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: wall_force_handler::<H>,
    });

    // `:wq`  (min_prefix=2 so `:w` still resolves to `:write`)
    reg.add(ExCommand {
        name: "wq",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: wq_handler::<H>,
    });

    // `:wq!`
    reg.add(ExCommand {
        name: "wq!",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: wq_force_handler::<H>,
    });

    // `:x`  (exact alias for wq)
    reg.add(ExCommand {
        name: "x",
        aliases: &["xi", "xit"],
        arg_kind: ArgKind::None,
        min_prefix: 1,
        run: wq_handler::<H>,
    });

    // `:x!`
    reg.add(ExCommand {
        name: "x!",
        aliases: &["xi!", "xit!"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: wq_force_handler::<H>,
    });

    // `:wqall` / `:wqa` — force=false (vim treats force as save errors, save=true)
    reg.add(ExCommand {
        name: "wqall",
        aliases: &["wqa"],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: wqall_handler::<H>,
    });

    // `:wqall!` / `:wqa!` — `min_prefix` keeps a shorter prefix on the
    // form without `!`
    reg.add(ExCommand {
        name: "wqall!",
        aliases: &["wqa!"],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: wqall_handler::<H>,
    });

    // `:xall` / `:xa` — alias for `:wqall` / `:wqa`
    reg.add(ExCommand {
        name: "xall",
        aliases: &["xa"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: wqall_handler::<H>,
    });

    // `:xall!` / `:xa!` — `min_prefix` keeps a shorter prefix on the
    // form without `!`
    reg.add(ExCommand {
        name: "xall!",
        aliases: &["xa!"],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: wqall_handler::<H>,
    });

    // `:qall` / `:qa`
    reg.add(ExCommand {
        name: "qall",
        aliases: &["qa"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: qall_handler::<H>,
    });

    // `:qall!` / `:qa!`
    reg.add(ExCommand {
        name: "qall!",
        aliases: &["qa!"],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: qall_force_handler::<H>,
    });

    // `:nohlsearch` / `:noh` / `:nohl` (min_prefix=3)
    reg.add(ExCommand {
        name: "nohlsearch",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: nohlsearch_handler::<H>,
    });

    // `:undo` / `:u`
    reg.add(ExCommand {
        name: "undo",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 1,
        run: undo_handler::<H>,
    });

    // `:redo` (min_prefix=3; `:r` resolves to `:read`, `:re` is ambiguous)
    reg.add(ExCommand {
        name: "redo",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: redo_handler::<H>,
    });

    // `:undolist` / `:undol` (min_prefix=5; shorter prefixes resolve to `:undo`)
    reg.add(ExCommand {
        name: "undolist",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: undolist_handler::<H>,
    });

    // `:earlier` (min_prefix=2; vim compat: `:ea`)
    reg.add(ExCommand {
        name: "earlier",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 2,
        run: earlier_handler::<H>,
    });

    // `:later` (min_prefix=3; `:lat` — avoids collision with any prefix of `:last*`)
    reg.add(ExCommand {
        name: "later",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: later_handler::<H>,
    });

    // `:edit` / `:e` (min_prefix=1; no other registered command starts with `e`)
    reg.add(ExCommand {
        name: "edit",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 1,
        run: edit_handler::<H>,
    });

    // `:edit!` / `:e!` (min_prefix=2)
    reg.add(ExCommand {
        name: "edit!",
        aliases: &["e!"],
        arg_kind: ArgKind::Path,
        min_prefix: 2,
        run: edit_force_handler::<H>,
    });

    // `:read` / `:r` (min_prefix=1; `:re` still ambiguous with `:redo` at min=3)
    reg.add(ExCommand {
        name: "read",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 1,
        run: read_handler::<H>,
    });

    // `:bdelete` / `:bd` (min_prefix=2)
    reg.add(ExCommand {
        name: "bdelete",
        aliases: &["bd"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: bdelete_handler::<H>,
    });

    // `:bdelete!` / `:bd!` (min_prefix=3)
    reg.add(ExCommand {
        name: "bdelete!",
        aliases: &["bd!"],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: bdelete_force_handler::<H>,
    });

    // `:bwipeout` / `:bw` (min_prefix=2)
    reg.add(ExCommand {
        name: "bwipeout",
        aliases: &["bw"],
        arg_kind: ArgKind::None,
        min_prefix: 2,
        run: bwipeout_handler::<H>,
    });

    // `:bwipeout!` / `:bw!` (min_prefix=3)
    reg.add(ExCommand {
        name: "bwipeout!",
        aliases: &["bw!"],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: bwipeout_force_handler::<H>,
    });

    // `:saveas {path}` / `:sav {path}` — write and rename buffer (min_prefix=3).
    reg.add(ExCommand {
        name: "saveas",
        aliases: &["sav"],
        arg_kind: ArgKind::Path,
        min_prefix: 3,
        run: saveas_handler::<H>,
    });

    // `:saveas!` / `:sav!` — `min_prefix` keeps a shorter prefix on the form
    // without `!`
    reg.add(ExCommand {
        name: "saveas!",
        aliases: &["sav!", "save!", "savea!"],
        arg_kind: ArgKind::Path,
        min_prefix: 7,
        run: saveas_force_handler::<H>,
    });

    // `:file [{name}]` — no-arg: show filename; with-arg: rename buffer (min_prefix=1).
    reg.add(ExCommand {
        name: "file",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 1,
        run: file_handler::<H>,
    });

    // `:cd [{path}]` — change working directory (no-arg → $HOME) (min_prefix=2).
    // Directory-only completion: `:cd <Tab>` offers subdirectories, not files.
    reg.add(ExCommand {
        name: "cd",
        aliases: &[],
        arg_kind: ArgKind::Directory,
        min_prefix: 2,
        run: cd_handler::<H>,
    });

    // `:pwd` — print working directory (min_prefix=3).
    reg.add(ExCommand {
        name: "pwd",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: pwd_handler::<H>,
    });

    // `:put [{reg}]` / `:pu [{reg}]` — paste register as new line below cursor.
    reg.add(ExCommand {
        name: "put",
        aliases: &["pu"],
        arg_kind: ArgKind::Register,
        min_prefix: 2,
        run: put_handler::<H>,
    });

    // `:put! [{reg}]` / `:pu!` — paste register as new line above cursor.
    reg.add(ExCommand {
        name: "put!",
        aliases: &["pu!"],
        arg_kind: ArgKind::Register,
        min_prefix: 3,
        run: put_above_handler::<H>,
    });

    // `:registers` / `:reg` (min_prefix=3; `:reg` via alias since "reg" < 3 chars)
    reg.add(ExCommand {
        name: "registers",
        aliases: &["reg"],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: registers_handler::<H>,
    });

    // `:marks` (min_prefix=5)
    reg.add(ExCommand {
        name: "marks",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: marks_handler::<H>,
    });

    // `:jumps` (min_prefix=5)
    reg.add(ExCommand {
        name: "jumps",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: jumps_handler::<H>,
    });

    // `:changes` (min_prefix=7)
    reg.add(ExCommand {
        name: "changes",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 7,
        run: changes_handler::<H>,
    });

    // `:yank` / `:y` (min_prefix=1; range-aware; optional [register] [count]).
    reg.add(ExCommand {
        name: "yank",
        aliases: &["y"],
        arg_kind: ArgKind::Raw,
        min_prefix: 1,
        run: yank_handler::<H>,
    });

    // `:join` / `:j` (min_prefix=1; range-aware; optional trailing [count]).
    reg.add(ExCommand {
        name: "join",
        aliases: &["j"],
        arg_kind: ArgKind::Raw,
        min_prefix: 1,
        run: join_handler::<H>,
    });

    // `:join!` / `:j!` — gJ semantics (no space, no leading-whitespace strip).
    // Registered as its own exact name/alias because `split_name_args` glues
    // a trailing `!` onto the command NAME (not into `args`), so `:j!` never
    // reaches the bare `join` entry above.
    reg.add(ExCommand {
        name: "join!",
        aliases: &["j!"],
        arg_kind: ArgKind::Raw,
        min_prefix: 5,
        run: join_bang_handler::<H>,
    });

    // `:delete` / `:d` (min_prefix=1; range-aware)
    reg.add(ExCommand {
        name: "delete",
        aliases: &["d"],
        arg_kind: ArgKind::Raw,
        min_prefix: 1,
        run: delete_handler::<H>,
    });

    // `:[range]normal[!] {keys}` — replay keystrokes through the vim FSM (#283).
    // `norm` is vim's documented abbreviation (min_prefix=4). The bang form is
    // registered separately because `split_name_args` glues a trailing `!` onto
    // the NAME; its min_prefix equals the full length so an ambiguity-free
    // shorter input (e.g. `:norma`) resolves to the non-bang entry, while the
    // `norm!` alias still covers the abbreviated bang. Both route to the same
    // handler (the bang only skips mappings, which hjkl replay never applies).
    reg.add(ExCommand {
        name: "normal",
        aliases: &["norm"],
        arg_kind: ArgKind::Raw,
        min_prefix: 4,
        run: normal_handler::<H>,
    });
    reg.add(ExCommand {
        name: "normal!",
        aliases: &["norm!"],
        arg_kind: ArgKind::Raw,
        min_prefix: 7,
        run: normal_handler::<H>,
    });

    // `:sort` (min_prefix=3; range-aware)
    reg.add(ExCommand {
        name: "sort",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: sort_handler::<H>,
    });

    // `:move` / `:m` — relocate lines (range-aware; takes a dest address).
    reg.add(ExCommand {
        name: "move",
        aliases: &["m"],
        arg_kind: ArgKind::Raw,
        min_prefix: 2,
        run: move_handler::<H>,
    });

    // `:copy` / `:co` / `:t` — duplicate lines (range-aware; dest address).
    reg.add(ExCommand {
        name: "copy",
        aliases: &["co", "t"],
        arg_kind: ArgKind::Raw,
        min_prefix: 2,
        run: copy_handler::<H>,
    });

    // `:substitute` / `:s` (min_prefix=1; range-aware)
    // `:&` and `:~` (repeat-last-substitute) are NOT registered here — their
    // non-alphabetic names cannot be parsed by `split_name_args`.  Deferred to
    // a future phase that extends the command-name parser.
    reg.add(ExCommand {
        name: "substitute",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 1,
        run: substitute_handler::<H>,
    });

    // `:set` / `:se` (min_prefix=2 — matches legacy COMMAND_NAMES line 47)
    reg.add(ExCommand {
        name: "set",
        aliases: &[],
        arg_kind: ArgKind::Setting,
        min_prefix: 2,
        run: set_handler::<H>,
    });

    // ---- Phase 8a ----------------------------------------------------------

    // `:foldindent` (min_prefix=5; `:foldi` is the shortest unambiguous form)
    reg.add(ExCommand {
        name: "foldindent",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: |editor, args, range| apply_fold_indent(editor, args, range),
    });

    // `:foldsyntax` (min_prefix=5; `:folds` is shortest — same as foldindent)
    reg.add(ExCommand {
        name: "foldsyntax",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: |editor, args, range| apply_fold_syntax(editor, args, range),
    });

    // `:global` / `:g` (min_prefix=1; range-aware)
    // `:global!/pat/cmd` is handled by global_match_handler (strips leading `!`).
    reg.add(ExCommand {
        name: "global",
        aliases: &["g"],
        // Completion-only: the argument is an inner ex command after `/pat/`.
        arg_kind: ArgKind::ExCommand,
        min_prefix: 1,
        run: |editor, args, range| global_match_handler(editor, args, range),
    });

    // `:global!` / `:g!` — negated form (same as `:vglobal`/`:v`). Registered
    // as its own exact name/alias because `split_name_args` glues a trailing
    // `!` onto the command NAME (not into `args`), so `:g!/pat/d` never
    // reaches the bare `global` entry above (its name would be `"g!"`, which
    // doesn't prefix-match `"global"`).
    reg.add(ExCommand {
        name: "global!",
        aliases: &["g!"],
        arg_kind: ArgKind::ExCommand,
        min_prefix: 7,
        run: |editor, args, range| crate::global::global_handler(editor, args, range, true),
    });

    // `:vglobal` / `:v` (min_prefix=1; range-aware)
    reg.add(ExCommand {
        name: "vglobal",
        aliases: &["v"],
        arg_kind: ArgKind::ExCommand,
        min_prefix: 1,
        run: |editor, args, range| vglobal_handler(editor, args, range),
    });

    // ---- Phase #187 -----------------------------------------------------------

    // `:comment` (min_prefix=3; toggle line comments; range-aware)
    reg.add(ExCommand {
        name: "comment",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: comment_handler::<H>,
    });

    // `:uncomment` (min_prefix=5; force-strip line comments; range-aware)
    reg.add(ExCommand {
        name: "uncomment",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5,
        run: uncomment_handler::<H>,
    });

    // `:syntax [on|off|enable|disable]` — vim-compat syntax-highlight toggle.
    // Engine never touches highlighting; this returns Ok so headless/nvim-api
    // paths see success. The TUI app overrides via its command-table `syntax`
    // entry to actually drop/re-attach bonsai layers.
    reg.add(ExCommand {
        name: "syntax",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: syntax_handler::<H>,
    });

    // `:redraw` — repaint without clearing (min_prefix=6; "redraw" is 6 chars).
    reg.add(ExCommand {
        name: "redraw",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 6,
        run: redraw_handler::<H>,
    });

    // `:redraw!` — clear terminal then repaint (min_prefix=7).
    reg.add(ExCommand {
        name: "redraw!",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 7,
        run: redraw_clear_handler::<H>,
    });

    // ---- Phase #207 ----------------------------------------------------------

    // `:retab [N]` — convert leading whitespace per expandtab/tabstop (min_prefix=3).
    reg.add(ExCommand {
        name: "retab",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: retab_handler::<H>,
    });

    // `:retab! [N]` — also convert internal whitespace runs (min_prefix=4).
    reg.add(ExCommand {
        name: "retab!",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 4,
        run: retab_bang_handler::<H>,
    });

    // ---- quickfix (#184) -----------------------------------------------------
    // min_prefix chosen so each 2-3 char prefix resolves unambiguously and does
    // not shadow `:cd`/`:colorscheme` etc.
    reg.add(ExCommand {
        name: "copen",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 4, // "cope"
        run: copen_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cclose",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "ccl"
        run: cclose_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cwindow",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "cw" — no other :c* command starts with "cw"
        run: cwindow_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cnext",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "cn"
        run: cnext_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cprevious",
        aliases: &["cprev", "cp"],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "cp"
        run: cprev_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cfirst",
        aliases: &["crewind"],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "cf"
        run: cfirst_handler::<H>,
    });
    reg.add(ExCommand {
        name: "clast",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "cla"
        run: clast_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cc",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 2, // exact "cc"
        run: cc_handler::<H>,
    });
    reg.add(ExCommand {
        name: "grep",
        aliases: &["vimgrep"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "gre"
        run: grep_handler::<H>,
    });
    reg.add(ExCommand {
        name: "make",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 4, // "make"
        run: make_handler::<H>,
    });

    // :cexpr / :cgetexpr / :caddexpr — populate quickfix from expression (#261)
    reg.add(ExCommand {
        name: "cexpr",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "cex"
        run: cexpr_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cgetexpr",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 5, // "cgete"
        run: cgetexpr_handler::<H>,
    });
    reg.add(ExCommand {
        name: "caddexpr",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "cad"
        run: caddexpr_handler::<H>,
    });

    // location-list family (#184 phase 3)
    reg.add(ExCommand {
        name: "lopen",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "lop"
        run: lopen_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lclose",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "lcl"
        run: lclose_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lwindow",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "lw" — no other :l* command starts with "lw"
        run: lwindow_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lnext",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "lne"
        run: lnext_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lprevious",
        aliases: &["lprev", "lp"],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "lp"
        run: lprev_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lfirst",
        aliases: &["lrewind"],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "lfi"
        run: lfirst_handler::<H>,
    });
    reg.add(ExCommand {
        name: "llast",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3, // "lla"
        run: llast_handler::<H>,
    });
    reg.add(ExCommand {
        name: "ll",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 2, // exact "ll"
        run: ll_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lgrep",
        aliases: &["lvimgrep"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "lgr"
        run: lgrep_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lmake",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 4, // "lmak"
        run: lmake_handler::<H>,
    });

    // :lexpr / :lgetexpr / :laddexpr — populate location list from expression (#261)
    reg.add(ExCommand {
        name: "lexpr",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "lex"
        run: lexpr_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lgetexpr",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 5, // "lgete"
        run: lgetexpr_handler::<H>,
    });
    reg.add(ExCommand {
        name: "laddexpr",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "lad"
        run: laddexpr_handler::<H>,
    });

    // :cbuffer / :cgetbuffer / :caddbuffer — populate quickfix from current buffer (#261)
    reg.add(ExCommand {
        name: "cbuffer",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "cb"
        run: cbuffer_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cgetbuffer",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5, // "cgetb"
        run: cgetbuffer_handler::<H>,
    });
    reg.add(ExCommand {
        name: "caddbuffer",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5, // "caddb"
        run: caddbuffer_handler::<H>,
    });

    // :cfile / :cgetfile / :caddfile — populate quickfix from file on disk (#261)
    reg.add(ExCommand {
        name: "cfile",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 4, // "cfil" — avoids ambiguity with :cfirst (min=2 "cf")
        run: cfile_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cgetfile",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 5, // "cgetf"
        run: cgetfile_handler::<H>,
    });
    reg.add(ExCommand {
        name: "caddfile",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 5, // "caddf"
        run: caddfile_handler::<H>,
    });

    // :lbuffer / :lgetbuffer / :laddbuffer — populate location list from current buffer (#261)
    reg.add(ExCommand {
        name: "lbuffer",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 2, // "lb"
        run: lbuffer_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lgetbuffer",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5, // "lgetb"
        run: lgetbuffer_handler::<H>,
    });
    reg.add(ExCommand {
        name: "laddbuffer",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5, // "laddb"
        run: laddbuffer_handler::<H>,
    });

    // :lfile / :lgetfile / :laddfile — populate location list from file on disk (#261)
    reg.add(ExCommand {
        name: "lfile",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 4, // "lfil" — avoids ambiguity with :lfirst (min=3 "lfi")
        run: lfile_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lgetfile",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 5, // "lgetf"
        run: lgetfile_handler::<H>,
    });
    reg.add(ExCommand {
        name: "laddfile",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 5, // "laddf"
        run: laddfile_handler::<H>,
    });

    // :colder / :cnewer / :lolder / :lnewer — list-stack navigation (#261 Phase 5b)
    // min_prefix for colder: "col" (3) — no clash with :colorscheme (min=5 "color")
    //   or :copen (min=4 "cope"). "col" is unambiguous.
    // min_prefix for cnewer: "cnew" (4) — needed to avoid matching :cnext (min=2 "cn"):
    //   "cn" and "cne" both resolve to cnext; "cnew" is the first prefix exclusive to cnewer.
    // min_prefix for lolder: "lol" (3) — no conflicts.
    // min_prefix for lnewer: "lnew" (4) — "lne" resolves to lnext; "lnew" is exclusive.
    reg.add(ExCommand {
        name: "colder",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "col"
        run: colder_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cnewer",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 4, // "cnew" — avoids clash with :cnext (min=2 "cn")
        run: cnewer_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lolder",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 3, // "lol"
        run: lolder_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lnewer",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 4, // "lnew" — avoids clash with :lnext (min=3 "lne")
        run: lnewer_handler::<H>,
    });

    // :cdo / :cfdo / :ldo / :lfdo — run a command per entry / per file (#261 Phase 5b "A2")
    // min_prefix for cdo:  "cdo" (3) — "cd" is `:cd` (exact), "cdo" is unambiguous.
    // min_prefix for cfdo: "cfd" (3) — "cf" is `:cfirst` (min=2); "cfd" is exclusive to cfdo.
    // min_prefix for ldo:  "ldo" (3) — no conflicts.
    // min_prefix for lfdo: "lfd" (3) — "lf" < lfirst min=3; "lfd" is exclusive to lfdo.
    reg.add(ExCommand {
        name: "cdo",
        aliases: &[],
        // Completion-only: the whole argument is an inner ex command.
        arg_kind: ArgKind::ExCommand,
        min_prefix: 3, // "cdo"
        run: cdo_handler::<H>,
    });
    reg.add(ExCommand {
        name: "cfdo",
        aliases: &[],
        arg_kind: ArgKind::ExCommand,
        min_prefix: 3, // "cfd" — avoids :cfirst (min=2 "cf")
        run: cfdo_handler::<H>,
    });
    reg.add(ExCommand {
        name: "ldo",
        aliases: &[],
        arg_kind: ArgKind::ExCommand,
        min_prefix: 3, // "ldo"
        run: ldo_handler::<H>,
    });
    reg.add(ExCommand {
        name: "lfdo",
        aliases: &[],
        arg_kind: ArgKind::ExCommand,
        min_prefix: 3, // "lfd" — avoids :lfirst (min=3 "lfi")
        run: lfdo_handler::<H>,
    });

    // `:preserve` — force-write the swap file immediately (issue #185).
    // min_prefix=3 so `:pre` resolves here.
    reg.add(ExCommand {
        name: "preserve",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: preserve_handler::<H>,
    });

    // `:recover [file]` — explicit swap-file recovery (issue #185).
    // min_prefix=3 so `:rec` resolves here.
    reg.add(ExCommand {
        name: "recover",
        aliases: &[],
        arg_kind: ArgKind::Path,
        min_prefix: 3,
        run: recover_handler::<H>,
    });

    // ---- :diagnostics / :ldiagnostics (#261 Phase 5b A3) --------------------

    // `:diagnostics` — populate quickfix from all-buffer LSP diags.
    // min_prefix=4 ("diag") — avoids clash with `:delete` (min=1 "d"),
    // `:delete` only claims single-letter prefixes; "dia" is unambiguous but
    // "diag" makes intent clear without shadowing anything.
    // No clash with `:diffthis`, `:diffget`, `:diffput` etc. (all start "diff").
    reg.add(ExCommand {
        name: "diagnostics",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 4, // "diag"
        run: diagnostics_handler::<H>,
    });

    // `:ldiagnostics` — populate location list from current-buffer LSP diags.
    // min_prefix=5 ("ldiag") — "ld" is ambiguous with :ldo (min=3 "ldo") only
    // at 2 chars; "ldi" is exclusive to ldiagnostics.  Use 5 for readability.
    reg.add(ExCommand {
        name: "ldiagnostics",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 5, // "ldiag"
        run: ldiagnostics_handler::<H>,
    });

    // ---- abbreviations (#abbreviations) -------------------------------------

    // `:abbreviate {lhs} {rhs}` / `:ab {lhs} {rhs}` — insert + cmdline abbrev.
    reg.add(ExCommand {
        name: "abbreviate",
        aliases: &["ab"],
        arg_kind: ArgKind::Raw,
        min_prefix: 2,
        run: abbreviate_handler::<H>,
    });

    // `:iabbrev {lhs} {rhs}` / `:iab {lhs} {rhs}` — insert-only abbrev.
    reg.add(ExCommand {
        name: "iabbrev",
        aliases: &["iab"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: iabbrev_handler::<H>,
    });

    // `:cabbrev {lhs} {rhs}` / `:cab {lhs} {rhs}` — cmdline-only abbrev.
    reg.add(ExCommand {
        name: "cabbrev",
        aliases: &["cab"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: cabbrev_handler::<H>,
    });

    // `:noreabbrev {lhs} {rhs}` — non-recursive insert + cmdline abbrev.
    reg.add(ExCommand {
        name: "noreabbrev",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 5,
        run: noreabbrev_handler::<H>,
    });

    // `:inoreabbrev {lhs} {rhs}` — non-recursive insert-only abbrev.
    reg.add(ExCommand {
        name: "inoreabbrev",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 6,
        run: inoreabbrev_handler::<H>,
    });

    // `:cnoreabbrev {lhs} {rhs}` — non-recursive cmdline-only abbrev.
    reg.add(ExCommand {
        name: "cnoreabbrev",
        aliases: &[],
        arg_kind: ArgKind::Raw,
        min_prefix: 6,
        run: cnoreabbrev_handler::<H>,
    });

    // `:unabbreviate {lhs}` / `:una {lhs}` — remove insert + cmdline abbrev.
    reg.add(ExCommand {
        name: "unabbreviate",
        aliases: &["una"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: unabbreviate_handler::<H>,
    });

    // `:iunabbrev {lhs}` / `:iun {lhs}` — remove insert-only abbrev.
    reg.add(ExCommand {
        name: "iunabbrev",
        aliases: &["iun"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: iunabbrev_handler::<H>,
    });

    // `:cunabbrev {lhs}` / `:cun {lhs}` — remove cmdline-only abbrev.
    reg.add(ExCommand {
        name: "cunabbrev",
        aliases: &["cun"],
        arg_kind: ArgKind::Raw,
        min_prefix: 3,
        run: cunabbrev_handler::<H>,
    });

    // `:abclear` — clear all insert + cmdline abbreviations.
    reg.add(ExCommand {
        name: "abclear",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 3,
        run: abclear_handler::<H>,
    });

    // `:iabclear` — clear all insert-only abbreviations.
    reg.add(ExCommand {
        name: "iabclear",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 4,
        run: iabclear_handler::<H>,
    });

    // `:cabclear` — clear all cmdline-only abbreviations.
    reg.add(ExCommand {
        name: "cabclear",
        aliases: &[],
        arg_kind: ArgKind::None,
        min_prefix: 4,
        run: cabclear_handler::<H>,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use hjkl_engine::DefaultHost;
    // ── register_builtins registry smoke ─────────────────────────────────────

    #[test]
    fn register_builtins_populates_quit_and_write() {
        let mut reg = crate::registry::Registry::<DefaultHost>::new();
        register_builtins(&mut reg);
        assert!(reg.resolve("quit").is_some());
        assert!(reg.resolve("q").is_some());
        assert!(reg.resolve("write").is_some());
        assert!(reg.resolve("w").is_some());
        assert!(reg.resolve("bdelete").is_some());
        assert!(reg.resolve("bd").is_some());
        assert!(reg.resolve("bwipeout").is_some());
        assert!(reg.resolve("bw").is_some());
        assert!(reg.resolve("substitute").is_some());
        assert!(reg.resolve("sort").is_some());
        assert!(reg.resolve("set").is_some());
        assert!(reg.resolve("nohlsearch").is_some());
        assert!(reg.resolve("noh").is_some());
    }
}
