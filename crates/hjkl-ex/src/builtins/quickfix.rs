//! Quickfix, location list, and `:diagnostics` built-in ex commands.

use crate::{
    effect::{
        ExEffect,
        QfCommand,
    },
    range::LineRange,
};
use hjkl_engine::Host;

// ---- quickfix (#184) -------------------------------------------------------

macro_rules! qf_handler {
    ($name:ident, $cmd:expr) => {
        pub(super) fn $name<H: Host>(
            _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
            _args: &str,
            _range: Option<LineRange>,
        ) -> Option<ExEffect> {
            Some(ExEffect::Quickfix($cmd))
        }
    };
}

qf_handler!(copen_handler, QfCommand::Open);
qf_handler!(cclose_handler, QfCommand::Close);
qf_handler!(cwindow_handler, QfCommand::Window);
qf_handler!(cnext_handler, QfCommand::Next);
qf_handler!(cprev_handler, QfCommand::Prev);
qf_handler!(cfirst_handler, QfCommand::First);
qf_handler!(clast_handler, QfCommand::Last);

/// `:cc [N]` — jump to the 1-based entry `N`; no arg means "current" (`Nth(0)`).
pub(super) fn cc_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let n = args.trim().parse::<usize>().unwrap_or(0);
    Some(ExEffect::Quickfix(QfCommand::Nth(n)))
}

/// `:grep <pattern>` — run ripgrep, populate the quickfix list, open the popup.
pub(super) fn grep_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let pat = args.trim();
    if pat.is_empty() {
        return Some(ExEffect::Error("E471: Argument required: grep".into()));
    }
    Some(ExEffect::Quickfix(QfCommand::Grep(pat.to_string())))
}

/// `:make [args]` — run `makeprg` (appending `args`), parse output via the
/// errorformat, populate the quickfix list, open the popup.
pub(super) fn make_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Make(args.trim().to_string())))
}

/// `:cexpr {expr}` — parse `expr` via errorformat, replace quickfix list, jump to first.
pub(super) fn cexpr_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Expr {
        text: args.trim().to_string(),
        append: false,
        jump: true,
    }))
}

/// `:cgetexpr {expr}` — parse `expr` via errorformat, replace quickfix list, no jump.
pub(super) fn cgetexpr_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Expr {
        text: args.trim().to_string(),
        append: false,
        jump: false,
    }))
}

/// `:caddexpr {expr}` — parse `expr` via errorformat, append to quickfix list, no jump.
pub(super) fn caddexpr_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Expr {
        text: args.trim().to_string(),
        append: true,
        jump: false,
    }))
}

// ---- location list (#184 phase 3) ------------------------------------------
// The `:l*` family mirrors the `:c*` family but targets the window-local
// location list via `ExEffect::Location`.

macro_rules! loc_handler {
    ($name:ident, $cmd:expr) => {
        pub(super) fn $name<H: Host>(
            _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
            _args: &str,
            _range: Option<LineRange>,
        ) -> Option<ExEffect> {
            Some(ExEffect::Location($cmd))
        }
    };
}

loc_handler!(lopen_handler, QfCommand::Open);
loc_handler!(lwindow_handler, QfCommand::Window);
loc_handler!(lclose_handler, QfCommand::Close);
loc_handler!(lnext_handler, QfCommand::Next);
loc_handler!(lprev_handler, QfCommand::Prev);
loc_handler!(lfirst_handler, QfCommand::First);
loc_handler!(llast_handler, QfCommand::Last);

/// `:ll [N]` — jump to the 1-based location entry `N`; no arg means "current".
pub(super) fn ll_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let n = args.trim().parse::<usize>().unwrap_or(0);
    Some(ExEffect::Location(QfCommand::Nth(n)))
}

/// `:lgrep <pattern>` — run ripgrep, populate the location list, open popup.
pub(super) fn lgrep_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let pat = args.trim();
    if pat.is_empty() {
        return Some(ExEffect::Error("E471: Argument required: lgrep".into()));
    }
    Some(ExEffect::Location(QfCommand::Grep(pat.to_string())))
}

/// `:lmake [args]` — run `makeprg` into the location list.
pub(super) fn lmake_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Make(args.trim().to_string())))
}

/// `:lexpr {expr}` — parse `expr` via errorformat, replace location list, jump to first.
pub(super) fn lexpr_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Expr {
        text: args.trim().to_string(),
        append: false,
        jump: true,
    }))
}

/// `:lgetexpr {expr}` — parse `expr` via errorformat, replace location list, no jump.
pub(super) fn lgetexpr_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Expr {
        text: args.trim().to_string(),
        append: false,
        jump: false,
    }))
}

/// `:laddexpr {expr}` — parse `expr` via errorformat, append to location list, no jump.
pub(super) fn laddexpr_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Expr {
        text: args.trim().to_string(),
        append: true,
        jump: false,
    }))
}

// ---- :cbuffer / :cgetbuffer / :caddbuffer (#261) ---------------------------

/// `:cbuffer` — parse current buffer via errorformat, replace quickfix list, jump to first.
pub(super) fn cbuffer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::FromBuffer {
        append: false,
        jump: true,
    }))
}

/// `:cgetbuffer` — parse current buffer via errorformat, replace quickfix list, no jump.
pub(super) fn cgetbuffer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::FromBuffer {
        append: false,
        jump: false,
    }))
}

/// `:caddbuffer` — parse current buffer via errorformat, append to quickfix list, no jump.
pub(super) fn caddbuffer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::FromBuffer {
        append: true,
        jump: false,
    }))
}

// ---- :cfile / :cgetfile / :caddfile (#261) ---------------------------------

/// `:cfile [path]` — read file, parse via errorformat, replace quickfix list, jump to first.
pub(super) fn cfile_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::FromFile {
        path: args.trim().to_string(),
        append: false,
        jump: true,
    }))
}

/// `:cgetfile [path]` — read file, parse via errorformat, replace quickfix list, no jump.
pub(super) fn cgetfile_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::FromFile {
        path: args.trim().to_string(),
        append: false,
        jump: false,
    }))
}

/// `:caddfile [path]` — read file, parse via errorformat, append to quickfix list, no jump.
pub(super) fn caddfile_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::FromFile {
        path: args.trim().to_string(),
        append: true,
        jump: false,
    }))
}

// ---- :lbuffer / :lgetbuffer / :laddbuffer (#261) ---------------------------

/// `:lbuffer` — parse current buffer via errorformat, replace location list, jump to first.
pub(super) fn lbuffer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::FromBuffer {
        append: false,
        jump: true,
    }))
}

/// `:lgetbuffer` — parse current buffer via errorformat, replace location list, no jump.
pub(super) fn lgetbuffer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::FromBuffer {
        append: false,
        jump: false,
    }))
}

/// `:laddbuffer` — parse current buffer via errorformat, append to location list, no jump.
pub(super) fn laddbuffer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::FromBuffer {
        append: true,
        jump: false,
    }))
}

// ---- :lfile / :lgetfile / :laddfile (#261) ---------------------------------

/// `:lfile [path]` — read file, parse via errorformat, replace location list, jump to first.
pub(super) fn lfile_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::FromFile {
        path: args.trim().to_string(),
        append: false,
        jump: true,
    }))
}

/// `:lgetfile [path]` — read file, parse via errorformat, replace location list, no jump.
pub(super) fn lgetfile_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::FromFile {
        path: args.trim().to_string(),
        append: false,
        jump: false,
    }))
}

/// `:laddfile [path]` — read file, parse via errorformat, append to location list, no jump.
pub(super) fn laddfile_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::FromFile {
        path: args.trim().to_string(),
        append: true,
        jump: false,
    }))
}

// ---- :colder / :cnewer / :lolder / :lnewer (#261 Phase 5b) ----------------

/// `:colder [N]` — activate an older quickfix list (default 1 step).
pub(super) fn colder_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let n = args.trim().parse::<usize>().unwrap_or(1).max(1);
    Some(ExEffect::Quickfix(QfCommand::Older(n)))
}

/// `:cnewer [N]` — activate a newer quickfix list (default 1 step).
pub(super) fn cnewer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let n = args.trim().parse::<usize>().unwrap_or(1).max(1);
    Some(ExEffect::Quickfix(QfCommand::Newer(n)))
}

/// `:lolder [N]` — activate an older location list (default 1 step).
pub(super) fn lolder_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let n = args.trim().parse::<usize>().unwrap_or(1).max(1);
    Some(ExEffect::Location(QfCommand::Older(n)))
}

/// `:lnewer [N]` — activate a newer location list (default 1 step).
pub(super) fn lnewer_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let n = args.trim().parse::<usize>().unwrap_or(1).max(1);
    Some(ExEffect::Location(QfCommand::Newer(n)))
}

// ---- :cdo / :cfdo / :ldo / :lfdo (#261 Phase 5b "A2") ---------------------

/// `:cdo {cmd}` — run `cmd` once per valid quickfix entry.
pub(super) fn cdo_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Do {
        cmd: args.to_string(),
        per_file: false,
    }))
}

/// `:cfdo {cmd}` — run `cmd` once per distinct file in the quickfix list.
pub(super) fn cfdo_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Do {
        cmd: args.to_string(),
        per_file: true,
    }))
}

/// `:ldo {cmd}` — run `cmd` once per valid location-list entry.
pub(super) fn ldo_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Do {
        cmd: args.to_string(),
        per_file: false,
    }))
}

/// `:lfdo {cmd}` — run `cmd` once per distinct file in the location list.
pub(super) fn lfdo_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Do {
        cmd: args.to_string(),
        per_file: true,
    }))
}

// ---- :diagnostics / :ldiagnostics (#261 Phase 5b A3) ----------------------

/// `:diagnostics` — populate the QUICKFIX list from LSP diagnostics across all
/// non-explorer buffer slots.
pub(super) fn diagnostics_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quickfix(QfCommand::Diagnostics))
}

/// `:ldiagnostics` — populate the LOCATION list from LSP diagnostics of the
/// current buffer slot.
pub(super) fn ldiagnostics_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Location(QfCommand::Diagnostics))
}
