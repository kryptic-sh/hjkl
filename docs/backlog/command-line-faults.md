# The command line, `-r` and listed files fail on unusual input

2027-01-02

Read from the code, not run.

- `parse_args` collects `std::env::args()`, which panics on an argument that is
  not valid UTF-8, so a file with such a name cannot be opened. It takes
  `args_os` and a token split that works on `OsString`.
- `list_swap_files` uses `print!`, which panics when the reader closes the pipe
  (`hjkl -r | head -1`).
- `list_swap_files` says `No swap files found` when the swap directory exists
  but cannot be read. Only a missing directory should say so.
- When `Reader::open` or `enter_terminal` fails, `run_terminal` drops the app
  without `shutdown` or the swap cleanup, so a language server can be orphaned
  and a swap file stays.
- Opens from the explorer, the pickers and the quickfix list pass the path
  through `to_string_lossy`, so a name that is not UTF-8 opens the wrong path.
  The split and tab opens can call `open_split`, `open_vsplit` and `open_tab`.
- `do_edit` refuses the argument `%`, so those callers get `E499` for a file
  whose path is exactly that.
