# The RPC modes

Read this before changing `--embed` or `--nvim-api`, or anything that reads or
writes a file on an RPC caller's behalf.

Both run hjkl without a terminal over stdin/stdout. `--embed` speaks
newline-delimited JSON-RPC 2.0 (`apps/hjkl/src/embed.rs`). `--nvim-api` speaks
msgpack-rpc with nvim's method names (`apps/hjkl/src/nvim_api/mod.rs`), so nvim
clients can drive it. The methods each one serves are the arms of its dispatch
`match`.

## Trust

- There is no authentication: whoever owns the pipe is the client.
- `:!`, `:r !`, range filters, `:make`, `:grep`, `:rg`, `:Anvil`, `:GitStage`,
  `:GitUnstage` and `:GitRevert` are refused unless `--allow-shell` is given.
- In both modes, a write to a path that resolves to a `.git` entry below the
  working directory, or into one, is refused, even with `--allow-shell`.
- In both modes, a path typed in `:e`, `:r`, `:w` or `:saveas` is refused if it
  is absolute or holds `..` (`check_fs_path`), or resolves outside the working
  directory. `:cd` is refused.
- The file named on the command line is opened wherever it is.
- In both modes, a buffer's stored name, and a file given to `:split`,
  `:vsplit`, `:tabnew` or `:diffsplit`, may be absolute, and is used only when
  it resolves inside the working directory. That includes a file named by an
  absolute path on the command line: it opens wherever it is and can be written
  back only when it resolves inside the working directory.
- In both modes, `%` expands before the check, so after `:e ok.txt` a `:w %`
  counts as a typed absolute path and is refused.
- In `--nvim-api`, a refused write runs no hook and creates no directory.
- In `--nvim-api`, format-on-save is skipped without `--allow-shell` and the
  file is saved unformatted.
- File reads are capped by `rpc_read_cap`, which `HJKL_RPC_READ_CAP` overrides,
  except that `--embed` reads the file named on the command line whole.
- Grammars are never fetched and built on demand; only cached ones load.
- The OS clipboard is off, so no OSC 52 escape lands in the protocol stream.
- A client can set a buffer's file name with `nvim_buf_set_name`, so
  `App::resolve_read_path` checks a name before it is read (git readers take it
  from `App::slot_read_path`) and `save::confine_save_path` before it is
  written.

## `--embed` notes

`hjkl_command` runs through the editor's command seam like the other modes: `|`
splits commands, `%` expands only where the command says so, the app and host
commands apply with their needs (shell, file, modifiable), saves and quits
enforce the E45, E13, E32 and E37 guards (so `:w` and `:saveas` to another
existing file need `!`, as in `--nvim-api` and nvim), `:x` writes only when
dirty, `:e` opens a second buffer (`:bprevious` returns), `:bd` on the last
buffer leaves an empty `[No Name]` and keeps the session, and `:s///c` is
refused because an RPC caller cannot answer a prompt. Error responses carry the
App's message text (`E: …`, `E492: …`, `E484: …`). `hjkl_input` feeds its keys
through the same key route typed keys take, as `Origin::Rpc`: mappings expand,
`:` opens the command line and runs it (so `hjkl_input(":w\r")` writes), and a
key the route does not consume falls through to the editor. A command run
directly as `Origin::Rpc` that needs a prompt (`:s///c`) is refused and leaves
the buffer unchanged, because the `Rpc` origin cannot prompt; a mapping's rhs
runs as `Origin::Mapping`, which may prompt and answer it with the rest of its
rhs.

## `--nvim-api` conventions

- Buffer ids start at 1. A missing, `Nil` or `0` handle means the current
  buffer.
- Window and tabpage ids are 0-based indices into the window table and the tab
  list, so `0` is a real one and only a missing or `Nil` handle means the
  current one. Tabpage ids shift when a tab closes.
- Handles are ext types: tag `0` buffer, `1` window, `2` tabpage, with the
  msgpack encoding of the id as payload. Raw integers are accepted too.
- Messages are bare msgpack values with no length prefix, and each response is
  flushed. A notification is dispatched and gets no response. EOF on stdin exits
  with status 0, and a message past `MAX_MSG_SIZE` ends the session.

Where the methods differ from nvim's:

- `nvim_buf_set_lines`, `nvim_buf_set_text`, `nvim_set_current_line` and
  `hjkl_set_buffer` rebuild the buffer and reset its undo history.
- `col()` and `getpos()` count columns in characters, where nvim counts bytes.
- `nvim_exec2` is not a vimscript interpreter: it runs each non-empty line of
  `src` as one ex command, and returns an empty `output`.
- `nvim_get_mode` reports only `n`, `i`, `v`, `V` and `\x16`, and `blocking` is
  always `false`.
- `nvim_create_buf` ignores `listed` and `scratch`.
- `nvim_set_keymap` honours only `noremap`. An unknown mode string falls back to
  `map` / `noremap`.
- `nvim_input` and `nvim_feedkeys` feed vim-notation keys through the same key
  route typed keys take, as `Origin::Rpc`: mappings expand and `:` opens the
  command line and runs its line. `nvim_feedkeys`'s `mode` and `escape_ks` are
  ignored (mappings expand regardless of the mode's remap flag). A command run
  directly as `Origin::Rpc` that needs a prompt (`:s///c`) is refused and leaves
  the buffer unchanged; a mapping's rhs runs as `Origin::Mapping`, which may
  prompt and answer it with the rest of its rhs.
