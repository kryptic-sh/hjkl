//! Drive a headless neovim process with an [`OracleCase`] and return the
//! outcome.

use crate::OracleCase;
use async_trait::async_trait;
use nvim_rs::{
    Handler,
    Neovim,
    Value,
    compat::tokio::Compat,
    create::tokio as create,
};
use tokio::process::ChildStdin;

/// State snapshot produced after replaying a case's keystrokes through neovim.
pub struct NvimOutcome {
    /// Full buffer content joined with `\n`. Trailing `\n` re-applied when the
    /// original `initial_buffer` ended with `\n` (nvim strips trailing empty
    /// lines from `get_lines`).
    pub buffer: String,
    /// `(row, col)` cursor, 0-based row. `col` is a **char** index, converted
    /// from the byte index nvim reports so it means the same thing as
    /// [`crate::HjklOutcome::cursor`]. Comparing nvim's raw byte column
    /// against hjkl's char column confined every corpus case to ASCII.
    pub cursor: (usize, usize),
    /// Lowercase mode name matching [`crate::hjkl_driver::HjklOutcome::mode`].
    pub mode: String,
    /// Contents of the default `"` register.
    pub default_register: String,
    /// Contents of the register the case named in
    /// [`crate::OracleCase::expected_register`], or `None` when it named
    /// none. Mirrors [`crate::HjklOutcome::pinned_register`].
    pub pinned_register: Option<String>,
}

// ── Noop handler ──────────────────────────────────────────────────────────────

/// Noop [`Handler`] — we never handle incoming requests or notifications from
/// the embedded nvim instance; we only send requests.
#[derive(Clone)]
struct NoopHandler;

#[async_trait]
impl Handler for NoopHandler {
    type Writer = Compat<ChildStdin>;
}

// ── Public API ────────────────────────────────────────────────────────────────

/// Returns `true` when `nvim` is on `PATH` and exits cleanly with `--version`.
pub fn nvim_available() -> bool {
    std::process::Command::new("nvim")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
}

/// Run `case` through a freshly-spawned headless neovim and return the state.
///
/// # Errors
///
/// Returns an error if nvim fails to spawn, if any RPC call fails, or if the
/// mode / register values cannot be extracted from the msgpack response.
pub async fn run_case(case: &OracleCase) -> anyhow::Result<NvimOutcome> {
    let (nvim, child) = spawn_nvim().await?;
    let result = run_case_inner(&nvim, case).await;
    shutdown_nvim(&nvim, child).await;
    result
}

/// Run `commands` through a freshly-spawned headless neovim — one
/// `nvim_command` RPC per command — and return the state.
///
/// The ex-command arm of [`run_case`]: seeding (buffer, cursor, option pins,
/// undo-history clearing) and the read-back are identical, only the middle
/// step differs (`nvim.command` per command instead of `nvim.input` over a
/// key string). Used by `examples/exfuzz.rs` to diff ex commands.
///
/// # Errors
///
/// Same error surface as [`run_case`]; additionally any RPC error from a
/// command (e.g. an unknown ex command) propagates.
pub async fn run_commands(case: &OracleCase, commands: &[&str]) -> anyhow::Result<NvimOutcome> {
    let (nvim, child) = spawn_nvim().await?;
    let result = async {
        seed_case(&nvim, case).await?;
        for cmd in commands {
            nvim.command(cmd).await?;
        }
        // Each `nvim.command` is its own RPC round-trip, so the awaited
        // response already implies the previous command has settled — no
        // extra sync barrier needed (unlike `nvim.input`).
        let cur_buf = nvim.get_current_buf().await?;
        let cur_win = nvim.get_current_win().await?;
        read_outcome(&nvim, case, &cur_buf, &cur_win).await
    }
    .await;
    shutdown_nvim(&nvim, child).await;
    result
}

/// Spawn nvim in headless embedded mode.
///
/// `--cmd "set modeline modelines=5"`: nvim --clean disables modeline by
/// default; re-enable so modeline oracle cases match vim's behaviour.
async fn spawn_nvim() -> anyhow::Result<(Neovim<Compat<ChildStdin>>, tokio::process::Child)> {
    use tokio::process::Command;

    let mut cmd = Command::new("nvim");
    cmd.args([
        "--headless",
        "--embed",
        "--clean",
        "-n",
        "--cmd",
        "set modeline modelines=5",
    ]);
    // Reap the child even if this future is cancelled mid-case.
    cmd.kill_on_drop(true);
    let (nvim, _io_handle, child) = create::new_child_cmd(&mut cmd, NoopHandler).await?;
    Ok((nvim, child))
}

/// Cleanly quit nvim; ignore shutdown errors. If nvim ignores `qa!` (e.g.
/// a desynced RPC stream), don't hang the test run on `wait()` — kill.
async fn shutdown_nvim(nvim: &Neovim<Compat<ChildStdin>>, mut child: tokio::process::Child) {
    let _ = nvim.command("qa!").await;
    if tokio::time::timeout(std::time::Duration::from_secs(5), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
}

async fn run_case_inner(
    nvim: &Neovim<Compat<ChildStdin>>,
    case: &OracleCase,
) -> anyhow::Result<NvimOutcome> {
    seed_case(nvim, case).await?;

    // 4. Apply keystrokes.
    //    `nvim_input` reads `<` as the start of a key-notation token (`<Esc>`,
    //    `<C-w>`, ...) and *blocks* waiting for the closing `>` if one never
    //    arrives — so a literal `<` (e.g. the `<<` outdent operator) would hang
    //    the RPC. Escape any `<` that does not open a valid token to `<lt>`.
    if !case.keys.is_empty() {
        nvim.input(&escape_literal_lt(&case.keys)).await?;
    }

    // 5. Synchronisation barrier — a round-trip ensures the previous input is
    //    fully processed before we read back state.
    nvim.command("echo 1").await?;

    let cur_buf = nvim.get_current_buf().await?;
    let cur_win = nvim.get_current_win().await?;
    read_outcome(nvim, case, &cur_buf, &cur_win).await
}

/// Seed nvim from `case`: buffer content, cursor, per-case option pins, then
/// clear nvim's undo history.
///
/// The RPC `set_lines` below records ONE undoable change in nvim, so a
/// replayed `u` would roll the buffer back to the pre-seed empty state while
/// hjkl's in-process editor (whose `View::from_str` seeding records nothing)
/// has an empty undo tree. Clearing here makes both engines start with empty
/// undo trees, so `u` / `<C-r>` diff honestly. Recipe, verified against nvim
/// 0.12.4: with 'undolevels' = -1 no change is recorded, the dummy no-op
/// `setline(1, getline(1))` wipes the tree, and restoring 1000 leaves the
/// buffer byte-identical.
async fn seed_case(nvim: &Neovim<Compat<ChildStdin>>, case: &OracleCase) -> anyhow::Result<()> {
    // 1. Set buffer content.
    //    nvim expects lines WITHOUT a trailing empty entry even when the content
    //    ends with '\n' (the implicit final newline is part of every vim buffer).
    let has_trailing_newline = case.initial_buffer.ends_with('\n');
    let mut lines: Vec<String> = case.initial_buffer.split('\n').map(str::to_owned).collect();
    // split('\n') on "hello\n" yields ["hello", ""] — drop the trailing empty.
    if has_trailing_newline && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }

    let cur_buf = nvim.get_current_buf().await?;
    cur_buf.set_lines(0, -1, false, lines).await?;

    // 2. Set initial cursor. The corpus counts columns in CHARS (hjkl's own
    //    encoding); nvim's `set_cursor` wants a 1-based row and a 0-based
    //    BYTE column.
    let (init_row, init_col) = case.initial_cursor;
    let init_byte_col = char_col_to_byte_col(nth_line(&case.initial_buffer, init_row), init_col);
    let cur_win = nvim.get_current_win().await?;
    cur_win
        .set_cursor((init_row as i64 + 1, init_byte_col as i64))
        .await?;

    // 3. Apply per-case indent settings so `>>` / `<<` match hjkl's output.
    //     `nvim --clean` defaults to noexpandtab / shiftwidth=8, which diverge
    //     from hjkl's defaults; the corpus pins both sides explicitly.
    //     `startofline` is set whenever indent settings are pinned: nvim
    //     defaults it OFF (cursor keeps its column after `>>`) whereas hjkl
    //     follows traditional vim (cursor → first non-blank), so align nvim
    //     with hjkl for these cases.
    let pins_indent = case.shiftwidth.is_some() || case.expandtab.is_some();
    if let Some(sw) = case.shiftwidth {
        nvim.command(&format!("set shiftwidth={sw} tabstop={sw}"))
            .await?;
    }
    if let Some(et) = case.expandtab {
        nvim.command(if et {
            "set expandtab"
        } else {
            "set noexpandtab"
        })
        .await?;
    }
    if pins_indent {
        nvim.command("set startofline").await?;
    }
    if let Some(tw) = case.textwidth {
        nvim.command(&format!("set textwidth={tw}")).await?;
    }
    if let Some(ts) = case.tabstop {
        nvim.command(&format!("set tabstop={ts}")).await?;
    }
    if let Some(ai) = case.autoindent {
        nvim.command(if ai {
            "set autoindent"
        } else {
            "set noautoindent"
        })
        .await?;
    }
    if let Some(ref fdm) = case.foldmethod {
        nvim.command(&format!("set foldmethod={fdm}")).await?;
    }

    // 3c. Clear the undo history created by the seeding above (see the
    //     function doc comment).
    nvim.command("set undolevels=-1").await?;
    nvim.command("call setline(1, getline(1))").await?;
    nvim.command("set undolevels=1000").await?;

    Ok(())
}

/// Read back nvim's post-replay state. Mirrors [`crate::HjklOutcome`]'s
/// field-for-field comparison surface: buffer, cursor, mode, registers.
async fn read_outcome(
    nvim: &Neovim<Compat<ChildStdin>>,
    case: &OracleCase,
    cur_buf: &nvim_rs::Buffer<Compat<ChildStdin>>,
    cur_win: &nvim_rs::Window<Compat<ChildStdin>>,
) -> anyhow::Result<NvimOutcome> {
    // 6. Read back buffer.
    let has_trailing_newline = case.initial_buffer.ends_with('\n');
    let raw_lines = cur_buf.get_lines(0, -1, false).await?;
    let mut buf_str = raw_lines.join("\n");
    // Re-apply the trailing newline that the original buffer had — but only
    // when nvim would actually write one. `nvim_buf_get_lines` collapses two
    // distinct internal states to the same `[""]` / `""` read-back:
    //   - a buffer with one genuinely empty line (e.g. `x` deleting the sole
    //     char of a single-char line) — nvim writes a 1-byte `"\n"` file.
    //   - a buffer emptied down to zero lines (`dG` from row 0, `:%d`) — an
    //     internal "ML_EMPTY" state that writes a 0-byte file.
    // `wordcount().bytes` (what `:w` would write) distinguishes them where
    // the line-based read-back cannot, so use it as the ground truth instead
    // of a blind `buf_str.is_empty()` check (verified against real nvim:
    // `x` on `"a\n"` → 1-byte file; `dG` on a multi-line buffer from row 0 →
    // 0-byte file, despite both reading back as `raw_lines == [""]`).
    let wordcount = nvim.call_function("wordcount", vec![]).await?;
    let nvim_byte_count = wordcount
        .as_map()
        .and_then(|m| {
            m.iter()
                .find(|(k, _)| k.as_str() == Some("bytes"))
                .and_then(|(_, v)| v.as_i64())
        })
        .unwrap_or(-1);
    let genuinely_empty = buf_str.is_empty() && nvim_byte_count == 0;
    if has_trailing_newline && !genuinely_empty {
        buf_str.push('\n');
    }

    // 7. Read back cursor (convert from 1-based row to 0-based). Clamp at 0
    //    so malformed RPC values can't wrap to huge usize garbage.
    let (nvim_row, nvim_col) = cur_win.get_cursor().await?;
    let row = (nvim_row - 1).max(0) as usize;
    let cursor = (
        row,
        byte_col_to_char_col(nth_line(&buf_str, row), nvim_col.max(0) as usize),
    );

    // 8. Read back mode.
    let mode_pairs = nvim.get_mode().await?;
    let mode_char = mode_pairs
        .into_iter()
        .find_map(|(k, v)| {
            if k == Value::from("mode") {
                v.as_str().map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_default();
    let mode = nvim_mode_to_string(&mode_char);

    // 9. Read back default register.
    let reg_val = nvim
        .call_function("getreg", vec![Value::from("\"")])
        .await?;
    let default_register = reg_val.as_str().unwrap_or("").to_owned();

    // 9a. Read back the register the case pinned, if any.
    let pinned_register = match case.expected_register.as_ref() {
        Some((reg, _)) => {
            let val = nvim
                .call_function("getreg", vec![Value::from(reg.to_string())])
                .await?;
            Some(val.as_str().unwrap_or("").to_owned())
        }
        None => None,
    };

    Ok(NvimOutcome {
        buffer: buf_str,
        cursor,
        mode,
        default_register,
        pinned_register,
    })
}

/// Line `row` of a `\n`-joined buffer, or `""` when the row is past its end.
fn nth_line(buffer: &str, row: usize) -> &str {
    buffer.split('\n').nth(row).unwrap_or("")
}

/// Char index within `line` for a 0-based BYTE index.
///
/// nvim always reports a column on a character boundary, but a malformed or
/// clamped value is walked down to the nearest one rather than panicking.
fn byte_col_to_char_col(line: &str, byte_col: usize) -> usize {
    let mut b = byte_col.min(line.len());
    while b > 0 && !line.is_char_boundary(b) {
        b -= 1;
    }
    line[..b].chars().count()
}

/// Byte index within `line` for a 0-based CHAR index. A column past the end
/// of the line answers the line's length, which is where nvim clamps too.
fn char_col_to_byte_col(line: &str, char_col: usize) -> usize {
    line.char_indices()
        .nth(char_col)
        .map_or(line.len(), |(i, _)| i)
}

/// Rewrite any `<` that does NOT open a valid key-notation token (`<Esc>`,
/// `<C-w>`, `<lt>`, ...) into the literal-`<` escape `<lt>`.
///
/// `nvim_input` blocks waiting for a closing `>` when it sees an unterminated
/// `<...>`, so a bare `<` (the `<<` outdent operator) would hang the RPC. A `<`
/// is treated as a token opener only when a matching `>` follows with a
/// plausible key name in between (`[A-Za-z][A-Za-z0-9_-]*`).
fn escape_literal_lt(keys: &str) -> String {
    let bytes = keys.as_bytes();
    let mut out = String::with_capacity(keys.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(end) = token_end(&bytes[i..]) {
                out.push_str(&keys[i..i + end]);
                i += end;
                continue;
            }
            out.push_str("<lt>");
            i += 1;
            continue;
        }
        // Copy one full UTF-8 char (keys are ASCII in practice, but be safe).
        let ch = keys[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// If `s` starts with a valid `<Name>` token, return its byte length (including
/// the angle brackets); otherwise `None`. `Name` must start with a letter and
/// contain only `[A-Za-z0-9_-]`, except that a modifier prefix may be followed
/// by a single punctuation key (`<C-]>`, `<C-\>`, `<M-.>`, ...) — i.e. one
/// printable ASCII char right after a `-` and right before the closing `>`.
fn token_end(s: &[u8]) -> Option<usize> {
    debug_assert_eq!(s[0], b'<');
    if s.len() < 3 || !s[1].is_ascii_alphabetic() {
        return None;
    }
    let mut j = 2;
    while j < s.len() {
        match s[j] {
            b'>' => return Some(j + 1),
            c if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' => j += 1,
            // Modifier + punctuation key, e.g. the `]` of `<C-]>`: accepted
            // only when immediately closed by `>`, so it can never leave an
            // unterminated `<...` for nvim_input to block on.
            c if c.is_ascii_graphic() && s[j - 1] == b'-' && s.get(j + 1) == Some(&b'>') => {
                return Some(j + 2);
            }
            _ => return None,
        }
    }
    None
}

/// Map nvim's short mode codes to the canonical lowercase strings used by the
/// oracle. Unknown codes are passed through so mismatches surface in the diff.
fn nvim_mode_to_string(code: &str) -> String {
    match code {
        "n" => "normal",
        "i" => "insert",
        "v" => "visual",
        "V" => "visual_line",
        "\u{16}" => "visual_block", // Ctrl-V
        other => return other.to_owned(),
    }
    .to_owned()
}

#[cfg(test)]
mod escape_tests {
    use super::escape_literal_lt;

    #[test]
    fn literal_double_left_angle_is_escaped() {
        assert_eq!(escape_literal_lt("10<<"), "10<lt><lt>");
        assert_eq!(escape_literal_lt("5<<"), "5<lt><lt>");
    }

    #[test]
    fn right_angle_is_untouched() {
        assert_eq!(escape_literal_lt("3>>"), "3>>");
        assert_eq!(escape_literal_lt("Vj>"), "Vj>");
    }

    #[test]
    fn valid_key_tokens_pass_through() {
        assert_eq!(escape_literal_lt("i x<Esc>"), "i x<Esc>");
        assert_eq!(escape_literal_lt("<C-w>v"), "<C-w>v");
        assert_eq!(escape_literal_lt("a<CR>b"), "a<CR>b");
    }

    #[test]
    fn unterminated_or_invalid_angle_is_escaped() {
        // No closing '>' at all.
        assert_eq!(escape_literal_lt("a<b"), "a<lt>b");
        // '<' followed by a non-letter is never a token opener.
        assert_eq!(escape_literal_lt("<1>"), "<lt>1>");
    }

    #[test]
    fn mixed_token_and_literal() {
        assert_eq!(escape_literal_lt("<Esc>2<<"), "<Esc>2<lt><lt>");
    }

    #[test]
    fn modifier_punctuation_tokens_pass_through() {
        // nvim key notation allows a single punctuation key after a modifier.
        assert_eq!(escape_literal_lt("i<C-]>x"), "i<C-]>x");
        assert_eq!(escape_literal_lt("<C-\\>"), "<C-\\>");
        assert_eq!(escape_literal_lt("<M-.>"), "<M-.>");
        // ...but an unterminated modifier+punct is still escaped.
        assert_eq!(escape_literal_lt("<C-]"), "<lt>C-]");
    }

    #[test]
    fn non_ascii_input_is_preserved() {
        assert_eq!(escape_literal_lt("é<é"), "é<lt>é");
        assert_eq!(escape_literal_lt("aé<Esc>"), "aé<Esc>");
    }
}
