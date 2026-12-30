# `:new` and `:vnew` ignore their file argument

2026-12-31

The host table's `new` and `vnew` handlers
(`apps/hjkl/src/app/command_table/host.rs`) drop `_line`, so `:new file` /
`:vnew file` open an empty unnamed window where nvim opens the named file;
`:new3` now reaches the handler too (C9b glued expansion) and opens an empty
window instead of nvim's file `3`. Other split-family commands (`:split`,
`:vsplit`, `:tabnew`, `:edit`) take the file from their argument; `write`
requires a leading space before its argument.

Fix: parse the path like `:split`/`:tabnew` do and open it in the new window;
probe nvim for `:new file`, `:new3`, `:vnew file`.
