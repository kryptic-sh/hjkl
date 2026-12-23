# `--nvim-api` refuses `:w` after `:e ok.txt`

2026-12-23

`:e` stores the resolved absolute path as the buffer's name (`do_edit`), and a
bare `:w` then passes it to `save_file_durable`, which refuses an absolute path.
Read from the code, not run; no test covers it.
