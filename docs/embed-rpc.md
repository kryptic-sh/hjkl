# The RPC modes

Read this before changing `--embed` or `--nvim-api`, or anything that reads or
writes a file on an RPC caller's behalf.

Both run hjkl without a terminal over stdin/stdout. `--embed` speaks
newline-delimited JSON-RPC 2.0 (`apps/hjkl/src/embed.rs`). `--nvim-api` speaks
msgpack-rpc with nvim's method names (`apps/hjkl/src/nvim_api.rs`), so nvim
clients can drive it. The methods each one serves are the arms of its dispatch
`match`.

## Trust

- There is no authentication: whoever owns the pipe is the client.
- `:!`, `:r !`, range filters, `:make`, `:grep` and `:Anvil` are refused unless
  `--allow-shell` is given.
- `:e`, `:r` and `:w` refuse a path that is absolute or holds `..`
  (`check_fs_path`). `:cd` is refused.
- The read cap is `RPC_READ_CAP`, overridden by `HJKL_RPC_READ_CAP`.
- Grammars are never fetched and built on demand; only cached ones load.
- The OS clipboard is off, so no OSC 52 escape lands in the protocol stream.
- `App::resolve_read_path` is the check for reading a buffer's own file name,
  which a client can set with `nvim_buf_set_name`.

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

- `nvim_buf_set_lines` and `nvim_buf_set_text` rebuild the buffer and reset its
  undo history.
- `nvim_exec2` is not a vimscript interpreter: it runs each non-empty line of
  `src` as one ex command, and returns an empty `output`.
- `nvim_get_mode` reports only `n`, `i`, `v`, `V` and `\x16`, and `blocking` is
  always `false`.
- `nvim_create_buf` ignores `listed` and `scratch`.
- `nvim_set_keymap` honours only `noremap`. An unknown mode string falls back to
  `map` / `noremap`.
