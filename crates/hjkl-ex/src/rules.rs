//! `|` command splitting (vim's `:help :bar`), which commands expand `%`/`#`
//! in their argument (vim's `:help cmdline-special`), and the rules behind
//! both.
//!
//! [`split_commands`] splits an ex line into the commands vim would run from
//! it, asking a caller-supplied classifier for each command's [`BarRule`].
//! [`bar_rule`] is the `hjkl-ex` table of rules; the app's command table
//! carries the same rule per entry for the commands it owns. [`expand_rule`]
//! says whether a `hjkl-ex` command's argument expands `%`, `#` and
//! `<cword>`-family tokens; the app's command table carries that rule too.

use crate::complete::range_prefix_len;
use crate::parse::split_name_args;

/// Where a `|` after a command goes (vim's `:help :bar`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum BarRule {
    /// `|` ends this command and starts the next one on the line.
    Splits,
    /// `|` is part of this command's argument: the rest of the line belongs
    /// to this command.
    InArgument,
    /// Like [`BarRule::Splits`], but only after the command's delimited
    /// `/pattern/replacement/` argument: a `|` inside the delimiters stays in
    /// the argument. Used for `:substitute`, whose delimiter in hjkl is always
    /// `/`. A `:s` argument with no leading `/` (bare `:s [flags] [count]`)
    /// splits like [`BarRule::Splits`].
    AfterDelimitedArg,
}

/// The [`BarRule`] of the canonical command `canonical_name`, called with
/// `args` (the text after the command word, leading whitespace stripped).
///
/// Most commands split at `|`. The rows follow probed vim/neovim behaviour
/// for the commands `hjkl-ex` runs, not `:help :bar`'s list verbatim — that
/// list is stale in places. It lists `:make`, yet neovim 0.13 splits
/// `:make hi | set nu` (and `:lmake hi | set nu`), so both split here; the
/// oracle's neovim 0.12.5 pin was not available to probe. It lists
/// `:registers`, yet `:reg | set nu` splits in neovim too. The rows:
///
/// - `!`: the shell filter keeps the rest of the line for the shell
///   (`:!echo hi | cat` is one pipeline).
/// - `global`, `global!`, `vglobal`: the argument ends in an inner ex command,
///   so the bar belongs to it (`:g/x/d | w` keeps `| w` in the argument).
///   hjkl's `:global` runs only its single-line subcommands (`d`, `s`, `j`,
///   `y`, `normal`) and does not split the inner line the way vim does.
/// - `normal`, `normal!`: the argument is keystrokes.
/// - `cdo`, `cfdo`, `ldo`, `lfdo`: the argument is an inner ex command.
/// - `read` with a `!` argument (`:r !cmd`), plus the glued spellings
///   `read!` and `r!` (`:read!cmd`, `:r!cmd`), which `split_name_args` hands
///   over with the bang attached: the shell command keeps its pipes. A file
///   argument splits (`:r file | set nu`). hjkl rejects the glued spellings
///   today; the rows keep the splitter vim-compatible.
///
/// `substitute` is the one [`BarRule::AfterDelimitedArg`] row: a `|` inside
/// the delimiters is part of the pattern or replacement.
///
/// A name with no row splits by default (`Splits`), including unknown names.
pub fn bar_rule(canonical_name: &str, args: &str) -> BarRule {
    if IN_ARGUMENT.contains(&canonical_name) {
        return BarRule::InArgument;
    }
    if AFTER_DELIMITED_ARG.contains(&canonical_name) {
        return BarRule::AfterDelimitedArg;
    }
    match canonical_name {
        "read" if args.trim_start().starts_with('!') => BarRule::InArgument,
        _ => BarRule::Splits,
    }
}

/// Canonical names whose argument keeps the rest of the line
/// ([`BarRule::InArgument`]): the shell filter `!` and the glued
/// `:read!cmd`/`:r!cmd` spellings `read!`/`r!`; the inner-command commands
/// `global`, `global!`, `vglobal`, `cdo`, `cfdo`, `ldo`, `lfdo`; and the
/// keystroke commands `normal`, `normal!`.
///
/// Every row except the special forms `!`, `read!` and `r!` is a canonical
/// name in `default_registry`; a test asserts that so a row cannot name a
/// command that left the registry.
const IN_ARGUMENT: &[&str] = &[
    "!", "read!", "r!", "global", "global!", "vglobal", "cdo", "cfdo", "ldo", "lfdo", "normal",
    "normal!",
];

/// Canonical names whose argument is scanned as `/pattern/replacement/` before
/// looking for a bar ([`BarRule::AfterDelimitedArg`]).
const AFTER_DELIMITED_ARG: &[&str] = &["substitute"];

/// Whether `%`, `#`, `<cword>`, `<cWORD>` and `<cfile>` expand in a command's
/// argument (vim's `:help cmdline-special`).
///
/// The default for a command with no rule is [`ExpandRule::None`]; see
/// [`expand_rule`] for the rules of the built-in commands.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ExpandRule {
    /// The argument is literal text: `%`, `#` and the `<cword>` family stay as
    /// typed.
    None,
    /// `%`, `#`, `<cword>`, `<cWORD>`, `<cfile>` and their `:mod` chains
    /// expand in the argument.
    Args,
}

/// The [`ExpandRule`] of the canonical command `canonical_name`.
///
/// Rows follow probed nvim 0.13 behaviour (`nvim --clean --headless`), not
/// `:help cmdline-special`'s general statement: `%` expands where the command
/// takes a file name or a shell command, and stays literal in patterns,
/// registers, keystrokes, expressions and option values. The [`ExpandRule::Args`]
/// rows:
///
/// - file commands: `write`, `write!`, `edit`, `edit!`, `read` (a file
///   argument, `:r %`, and a shell command, `:r !echo %`, both probed),
///   `saveas`, `saveas!`, `file`, `cd`, `recover`;
/// - commands that read a file named in their argument: `cfile`, `lfile`,
///   `cgetfile`, `lgetfile`, `caddfile`, `laddfile` (probed: `:cfile %`
///   reads the current file);
/// - commands whose whole argument goes to a shell or a program: `!` (the
///   `:!cmd` filter), the glued `read!`/`r!` spellings `split_name_args`
///   hands over with the bang attached (hjkl rejects the glued spelling
///   today; the rows keep the rule vim-shaped, as `bar_rule` does for
///   splitting), `grep`, `lgrep`, `make`, `lmake` (probed: `%` expands in the
///   pattern and the arguments).
///
/// Every other command is [`ExpandRule::None`], including `substitute`,
/// `global`, `vglobal`, `normal`, `put`, `delete` and `set`: probed literals
/// (`:s/50%/X/`, `:g/%/d`, `:normal A%`, `:put %` uses the `%` register,
/// `:set errorformat=%f:%l:%m`). `wq`, `wq!`, `x` and `x!` are
/// [`ExpandRule::None`] too: hjkl's handlers ignore any file argument, so
/// vim's expansion of `%` in `:wq a%b` has nothing to act on. That file-argument
/// gap is separate from this table.
pub fn expand_rule(canonical_name: &str) -> ExpandRule {
    if ARGS.contains(&canonical_name) {
        ExpandRule::Args
    } else {
        ExpandRule::None
    }
}

/// Canonical names whose argument expands `%`, `#` and the `<cword>` family
/// ([`ExpandRule::Args`]).
///
/// Every row except the special forms `!`, `read!` and `r!` is a canonical
/// name in `default_registry`; a test asserts that so a row cannot name a
/// command that left the registry. hjkl rejects the glued `read!`/`r!`
/// spellings today (as `bar_rule` notes for splitting); the rows keep the
/// expansion rule vim-shaped.
const ARGS: &[&str] = &[
    "!", "read!", "r!", "write", "write!", "edit", "edit!", "read", "saveas", "saveas!", "file",
    "cd", "grep", "lgrep", "make", "lmake", "cfile", "lfile", "cgetfile", "lgetfile", "caddfile",
    "laddfile", "recover",
];

/// Whether `name` can be put into an ex command line as it is: it holds no
/// `|`, which [`split_commands`] splits at, and no line break.
///
/// [`complete_arg`](crate::complete_arg) offers no name that fails this.
pub fn fits_command_line(name: &str) -> bool {
    !name.contains([
        '|', '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
    ])
}

/// Split `line` into its `|`-separated commands the way vim does.
///
/// Each returned slice borrows `line` and has its leading and trailing
/// whitespace trimmed. Empty segments (a trailing `|`, a leading `|`, the
/// empty middle of `||`) are omitted: vim's `:|` is its `:print` command,
/// which hjkl does not have.
///
/// The line is scanned one command at a time:
///
/// 1. skip whitespace (a `|` here is an empty segment);
/// 2. scan the leading range lexically ([`range_prefix_len`]);
/// 3. recognise the non-alphabetic forms — `!`, `&&`/`&`, and the `>`/`<`
///    shift run — and otherwise split the word and its arguments with
///    [`split_name_args`];
/// 4. ask `classify(word, args)` for the rule, where `args` is the text after
///    the word with leading whitespace stripped (the caller canonicalises
///    `word`);
/// 5. apply the rule: [`BarRule::InArgument`] keeps the rest of the line as
///    this command's segment, [`BarRule::Splits`] splits at the first
///    unescaped `|` after the word, and [`BarRule::AfterDelimitedArg`]
///    consumes `/pattern/replacement/` (respecting `\` escapes, as
///    `hjkl_engine::substitute` does) and then splits like
///    [`BarRule::Splits`]. An unclosed delimiter or a replacement without a
///    closing `/` keeps the rest of the line in the command's argument.
///
/// A `|` immediately preceded by `\` never splits, and the backslash and the
/// bar stay in the segment text; unescaping them is the command's own job
/// (`:s/a\|b/X/` needs the `\|` as regex alternation).
pub fn split_commands<'a>(line: &'a str, classify: &dyn Fn(&str, &str) -> BarRule) -> Vec<&'a str> {
    let bytes = line.as_bytes();
    let mut segments = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        pos = skip_whitespace(bytes, pos);
        if pos >= bytes.len() {
            break;
        }
        if bytes[pos] == b'|' {
            // A bar at command position is an empty segment.
            pos += 1;
            continue;
        }
        let start = pos;
        let rest = &line[start..];
        let range_len = range_prefix_len(rest);
        let after_range = &rest[range_len..];
        let (word, args, word_len) = command_head(after_range);
        let split_from = range_len + word_len;
        let bar = match classify(word, args) {
            BarRule::InArgument => None,
            BarRule::Splits => find_unescaped_bar(rest, split_from),
            BarRule::AfterDelimitedArg => match scan_substitute_arg(rest, split_from) {
                SubstituteArg::NotDelimited => find_unescaped_bar(rest, split_from),
                SubstituteArg::Unclosed => None,
                SubstituteArg::AfterDelimiters(at) => find_unescaped_bar(rest, at),
            },
        };
        match bar {
            Some(at) => {
                segments.push(rest[..at].trim_end());
                pos = start + at + 1;
            }
            None => {
                segments.push(rest.trim_end());
                break;
            }
        }
    }
    segments
}

/// Byte offset of the first non-whitespace byte in `bytes` at or after `pos`,
/// or `bytes.len()` when the rest is whitespace.
fn skip_whitespace(bytes: &[u8], pos: usize) -> usize {
    pos + bytes[pos..]
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len() - pos)
}

/// Split the text after the leading range into `(word, args, word_len)`.
/// `word_len` is the byte offset just past the word in `after_range`, where a
/// [`BarRule::Splits`] scan starts. `args` has its leading whitespace
/// stripped.
fn command_head(after_range: &str) -> (&str, &str, usize) {
    let bytes = after_range.as_bytes();
    match bytes.first() {
        Some(b'!') => ("!", after_range[1..].trim_start(), 1),
        // `&&` before `&`.
        Some(b'&') if bytes.get(1) == Some(&b'&') => ("&&", after_range[2..].trim_start(), 2),
        Some(b'&') => ("&", after_range[1..].trim_start(), 1),
        // `:[range]>>>>` / `:<`: the run of shift chars is the word.
        Some(&c @ (b'>' | b'<')) => {
            let end = bytes.iter().position(|&b| b != c).unwrap_or(bytes.len());
            (&after_range[..end], after_range[end..].trim_start(), end)
        }
        _ => {
            let (word, args) = split_name_args(after_range);
            (word, args, word.len())
        }
    }
}

/// The first byte offset of an unescaped `|` in `s` at or after `from`.
/// A `|` immediately preceded by `\` is escaped (probed in vim: `\\|` with
/// two backslashes does not split either).
fn find_unescaped_bar(s: &str, from: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    (from..bytes.len()).find(|&i| bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\'))
}

/// What [`scan_substitute_arg`] found after the `:substitute` word.
enum SubstituteArg {
    /// The argument is not `/`-delimited (bare `:s [flags] [count]`): split
    /// like `Splits`.
    NotDelimited,
    /// A delimiter opened and never closed: the rest of the line is the
    /// argument, so nothing splits.
    Unclosed,
    /// The argument's pattern and replacement are closed; this is the offset
    /// just past the replacement's closing `/`.
    AfterDelimiters(usize),
}

/// Scan a `:substitute` argument from `from` (just past the command word):
/// `/pattern/replacement/` with `\` escaping the next byte, then report the
/// offset after the replacement's closing delimiter.
fn scan_substitute_arg(s: &str, from: usize) -> SubstituteArg {
    let bytes = s.as_bytes();
    let open = from
        + bytes.get(from..).map_or(0, |rest| {
            rest.iter()
                .position(|b| !b.is_ascii_whitespace())
                .unwrap_or(rest.len())
        });
    if bytes.get(open) != Some(&b'/') {
        return SubstituteArg::NotDelimited;
    }
    // After the opening `/`: pattern, then replacement, each closed by an
    // unescaped `/`.
    let Some(after_pattern) = skip_delimited(bytes, open + 1) else {
        return SubstituteArg::Unclosed;
    };
    let Some(after_replacement) = skip_delimited(bytes, after_pattern) else {
        return SubstituteArg::Unclosed;
    };
    SubstituteArg::AfterDelimiters(after_replacement)
}

/// Offset just past the next unescaped `/` in `bytes` at or after `from`, or
/// `None` if there is none. `\` consumes the byte after it, matching
/// `hjkl_engine::substitute`'s `split_on_slash`.
fn skip_delimited(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += if i + 1 < bytes.len() { 2 } else { 1 };
        } else if bytes[i] == b'/' {
            return Some(i + 1);
        } else {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Split with the `hjkl-ex` registry canonicalising the command word, as
    /// the app's classifier does.
    fn splits(line: &str) -> Vec<&str> {
        let reg = crate::default_registry::<hjkl_engine::DefaultHost>();
        split_commands(line, &|word, args| {
            let canonical = reg.resolve(word).map_or(word, |cmd| cmd.name);
            bar_rule(canonical, args)
        })
    }

    #[test]
    fn a_single_command_is_unchanged() {
        assert_eq!(splits("set nu"), vec!["set nu"]);
        assert_eq!(splits("  w  "), vec!["w"]);
        assert_eq!(splits(""), Vec::<&str>::new());
    }

    #[test]
    fn bars_split_two_commands() {
        assert_eq!(splits("w | q"), vec!["w", "q"]);
        assert_eq!(splits("set nu | set rnu"), vec!["set nu", "set rnu"]);
    }

    #[test]
    fn each_segment_keeps_its_own_range() {
        assert_eq!(splits("%s/a/b/ | 2,3d"), vec!["%s/a/b/", "2,3d"]);
        assert_eq!(splits("1,2d | 3,4d"), vec!["1,2d", "3,4d"]);
        assert_eq!(splits(":/pat/ | e x"), vec![":/pat/", "e x"]);
        assert_eq!(splits("/pat/ | e x"), vec!["/pat/", "e x"]);
        assert_eq!(splits("5 | set nu"), vec!["5", "set nu"]);
    }

    #[test]
    fn empty_segments_are_skipped() {
        assert_eq!(splits("set nu |"), vec!["set nu"]);
        assert_eq!(splits("set nu || set rnu"), vec!["set nu", "set rnu"]);
        assert_eq!(splits("| set nu"), vec!["set nu"]);
        assert_eq!(splits(" | "), Vec::<&str>::new());
    }

    #[test]
    fn shell_filter_keeps_the_bar() {
        assert_eq!(splits("!cmd | cat"), vec!["!cmd | cat"]);
        assert_eq!(splits("%!cmd | cat"), vec!["%!cmd | cat"]);
        assert_eq!(splits("!cmd | cat | w"), vec!["!cmd | cat | w"]);
    }

    #[test]
    fn global_keeps_the_bar_in_its_inner_command() {
        assert_eq!(splits("g/x/d | w"), vec!["g/x/d | w"]);
        assert_eq!(splits("v/x/d | w"), vec!["v/x/d | w"]);
        assert_eq!(splits("g!/x/d | w"), vec!["g!/x/d | w"]);
        assert_eq!(splits("%v/x/s/a/b/ | w"), vec!["%v/x/s/a/b/ | w"]);
    }

    #[test]
    fn normal_keeps_the_bar_as_keystrokes() {
        assert_eq!(splits("normal A|x"), vec!["normal A|x"]);
        assert_eq!(splits("normal! A|x"), vec!["normal! A|x"]);
        assert_eq!(splits("norm A|x"), vec!["norm A|x"]);
        assert_eq!(splits("%normal A|x"), vec!["%normal A|x"]);
    }

    #[test]
    fn cdo_keeps_the_bar_and_make_splits() {
        assert_eq!(splits("cdo s/a/b/ | w"), vec!["cdo s/a/b/ | w"]);
        assert_eq!(splits("cfdo s/a/b/ | w"), vec!["cfdo s/a/b/ | w"]);
        assert_eq!(splits("ldo s/a/b/ | w"), vec!["ldo s/a/b/ | w"]);
        assert_eq!(splits("lfdo s/a/b/ | w"), vec!["lfdo s/a/b/ | w"]);
        // Neovim 0.13 splits `:make hi | set nu` and `:lmake hi | set nu`
        // even though `:help :bar` lists `:make`.
        assert_eq!(splits("make all | tee log"), vec!["make all", "tee log"]);
        assert_eq!(splits("lmake all | tee log"), vec!["lmake all", "tee log"]);
    }

    #[test]
    fn read_splits_after_a_file_but_not_after_a_shell_command() {
        assert_eq!(splits("r file.txt | set nu"), vec!["r file.txt", "set nu"]);
        assert_eq!(
            splits("read file.txt | set nu"),
            vec!["read file.txt", "set nu"]
        );
        assert_eq!(
            splits("0read file.txt | set nu"),
            vec!["0read file.txt", "set nu"]
        );
        assert_eq!(splits("read !cmd | x"), vec!["read !cmd | x"]);
        assert_eq!(splits("r !echo hi | cat"), vec!["r !echo hi | cat"]);
        assert_eq!(splits("0r !echo hi | cat"), vec!["0r !echo hi | cat"]);
        // Glued bang spellings (rejected by hjkl today, kept vim-shaped).
        assert_eq!(splits("read!echo hi | cat"), vec!["read!echo hi | cat"]);
        assert_eq!(splits("r!echo hi | cat"), vec!["r!echo hi | cat"]);
    }

    #[test]
    fn substitute_scans_its_delimited_argument_first() {
        assert_eq!(splits("s/a|b/Y/"), vec!["s/a|b/Y/"]);
        assert_eq!(splits("s/a/X|Y/"), vec!["s/a/X|Y/"]);
        assert_eq!(splits("s/a/X/ | set nu"), vec!["s/a/X/", "set nu"]);
        assert_eq!(splits("s/a/X/g | set nu"), vec!["s/a/X/g", "set nu"]);
        assert_eq!(splits("%s/a/X/|w"), vec!["%s/a/X/", "w"]);
        // `\|` stays in the pattern as regex alternation, backslash included.
        assert_eq!(splits("s/a\\|b/X/"), vec!["s/a\\|b/X/"]);
        assert_eq!(splits("s/a\\|b/X/ | set nu"), vec!["s/a\\|b/X/", "set nu"]);
        // `\/` does not close the delimiter.
        assert_eq!(splits("s/a\\/b/X/ | w"), vec!["s/a\\/b/X/", "w"]);
        // No closing `/` after the replacements: the rest is the replacement.
        assert_eq!(splits("s/a/X | set nu"), vec!["s/a/X | set nu"]);
        assert_eq!(splits("s/a|b"), vec!["s/a|b"]);
        // Bare `:s` with flags sorts like a normal command.
        assert_eq!(splits("s | set nu"), vec!["s", "set nu"]);
        assert_eq!(splits("s g | set nu"), vec!["s g", "set nu"]);
    }

    #[test]
    fn escaped_bar_stays_in_the_segment() {
        assert_eq!(splits("set a\\|b"), vec!["set a\\|b"]);
        // A bar immediately after a backslash is escaped even with an even run.
        assert_eq!(splits("set a\\\\|b"), vec!["set a\\\\|b"]);
    }

    #[test]
    fn special_forms_split() {
        assert_eq!(splits("& | set nu"), vec!["&", "set nu"]);
        assert_eq!(splits("3& | set nu"), vec!["3&", "set nu"]);
        assert_eq!(splits("&& | set nu"), vec!["&&", "set nu"]);
        assert_eq!(splits("1,2&& | set nu"), vec!["1,2&&", "set nu"]);
        assert_eq!(splits("> | set nu"), vec![">", "set nu"]);
        assert_eq!(splits("2,3>> | set nu"), vec!["2,3>>", "set nu"]);
        assert_eq!(splits("< | set nu"), vec!["<", "set nu"]);
        assert_eq!(splits("0put | set nu"), vec!["0put", "set nu"]);
        assert_eq!(splits("0put! a | set nu"), vec!["0put! a", "set nu"]);
    }

    #[test]
    fn unknown_command_names_split() {
        assert_eq!(splits("Notacmd123 | set nu"), vec!["Notacmd123", "set nu"]);
        assert_eq!(splits("frobnicate a | w"), vec!["frobnicate a", "w"]);
    }

    #[test]
    fn the_rule_table_matches_the_classifier() {
        let read_shell = |name: &str, args: &str| bar_rule(name, args);
        assert_eq!(read_shell("!", "cmd | cat"), BarRule::InArgument);
        assert_eq!(read_shell("global", "/x/d | w"), BarRule::InArgument);
        assert_eq!(read_shell("global!", "/x/d | w"), BarRule::InArgument);
        assert_eq!(read_shell("vglobal", "/x/d | w"), BarRule::InArgument);
        assert_eq!(read_shell("normal", "A|x"), BarRule::InArgument);
        assert_eq!(read_shell("normal!", "A|x"), BarRule::InArgument);
        assert_eq!(read_shell("cdo", "s/a/b/ | w"), BarRule::InArgument);
        assert_eq!(read_shell("cfdo", "s/a/b/ | w"), BarRule::InArgument);
        assert_eq!(read_shell("ldo", "s/a/b/ | w"), BarRule::InArgument);
        assert_eq!(read_shell("lfdo", "s/a/b/ | w"), BarRule::InArgument);
        // Neovim 0.13 splits `:make`/`:lmake` despite `:help :bar`, and
        // `:registers` too.
        assert_eq!(read_shell("make", "a | b"), BarRule::Splits);
        assert_eq!(read_shell("lmake", "a | b"), BarRule::Splits);
        assert_eq!(read_shell("registers", "| set nu"), BarRule::Splits);
        assert_eq!(read_shell("read", "!cmd | cat"), BarRule::InArgument);
        assert_eq!(read_shell("read!", "cmd | cat"), BarRule::InArgument);
        assert_eq!(read_shell("r!", "cmd | cat"), BarRule::InArgument);
        assert_eq!(read_shell("read", " file | set nu"), BarRule::Splits);
        assert_eq!(read_shell("read", ""), BarRule::Splits);
        assert_eq!(
            read_shell("substitute", "/a/b/"),
            BarRule::AfterDelimitedArg
        );
        assert_eq!(read_shell("set", "nu | set rnu"), BarRule::Splits);
        assert_eq!(read_shell("quit", "| set nu"), BarRule::Splits);
        assert_eq!(read_shell("", "| set nu"), BarRule::Splits);
    }

    /// Every row of the rule tables names a real canonical command in the
    /// default registry, except the special forms that are not registry
    /// entries (`!`, and the glued `read!`/`r!` spellings).
    #[test]
    fn every_rule_row_names_a_registry_command() {
        let reg = crate::default_registry::<hjkl_engine::DefaultHost>();
        let special = ["!", "read!", "r!"];
        for name in IN_ARGUMENT.iter().chain(AFTER_DELIMITED_ARG) {
            assert_ne!(bar_rule(name, ""), BarRule::Splits, "`{name}` lost its row");
            if special.contains(name) {
                assert!(
                    reg.resolve(name).is_none(),
                    "`{name}` became a registry entry"
                );
                continue;
            }
            assert_eq!(
                reg.resolve(name).map(|cmd| cmd.name),
                Some(*name),
                "`{name}` is not a canonical hjkl-ex command"
            );
        }
    }

    #[test]
    fn expansion_rows_expand_and_other_commands_stay_literal() {
        for name in ARGS {
            assert_eq!(expand_rule(name), ExpandRule::Args, "`{name}` lost its row");
        }
        // Probed literals: patterns, registers, keystrokes, option values.
        for name in [
            "substitute",
            "global",
            "global!",
            "vglobal",
            "normal",
            "normal!",
            "put",
            "delete",
            "set",
            "sort",
            "cdo",
            "earlier",
            "unknown-command",
        ] {
            assert_eq!(
                expand_rule(name),
                ExpandRule::None,
                "`{name}` must keep its argument literal"
            );
        }
    }

    /// Every [`ARGS`] row names a real canonical command in the default
    /// registry, except the special forms `!`, `read!` and `r!` (the shell
    /// filter and the glued `:r!cmd` spellings `split_name_args` produces).
    #[test]
    fn every_expansion_row_names_a_registry_command() {
        let reg = crate::default_registry::<hjkl_engine::DefaultHost>();
        let special = ["!", "read!", "r!"];
        for name in ARGS {
            assert_eq!(expand_rule(name), ExpandRule::Args, "`{name}` lost its row");
            if special.contains(name) {
                assert!(
                    reg.resolve(name).is_none(),
                    "`{name}` became a registry entry"
                );
                continue;
            }
            assert_eq!(
                reg.resolve(name).map(|cmd| cmd.name),
                Some(*name),
                "`{name}` is not a canonical hjkl-ex command"
            );
        }
    }

    #[test]
    fn a_name_with_a_bar_or_a_line_break_does_not_fit_a_command_line() {
        for name in [
            "a|b",
            "a\nb",
            "a\rb",
            "a\u{b}b",
            "a\u{c}b",
            "a\u{85}b",
            "a\u{2028}b",
            "a\u{2029}b",
        ] {
            assert!(!fits_command_line(name), "{name:?}");
        }
        for name in ["", "a b", "!x", "a%#<b>\\c;&"] {
            assert!(fits_command_line(name), "{name:?}");
        }
    }
}
