# Refactor: libraries

**Status: in progress (2026-12-29) — moves L1–L15 and cuts LC1–LC11 done;
LC12–LC14 remain.** Part of [the refactor](./refactor.md), which holds the
rules, checks and silent breakage.

Covers the other published crates. Every public item keeps its path.

## Moves

| Slice | Source                               | Modules                                                                                                                                                                                                                                                             | Watch                                                    |
| ----- | ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| L1    | `hjkl-ex` `builtins.rs`              | `builtins/`: `files`, `read`, `history`, `lines`, `sort`, `retab`, `comment`, `substitute`, `shift`, `normal`, `quickfix` (with `:diagnostics`), `abbrev`, `info`, `set`, `screen` (`:nohlsearch`, `:redraw`, `:syntax`), `swap` (`:preserve`, `:recover`), `table` | `register_builtins` moves whole to `table.rs`            |
| L2    | `hjkl-ex` `complete.rs`              | `complete/`: `path.rs` takes path completion and its cache                                                                                                                                                                                                          |                                                          |
| L3    | `hjkl-bonsai` `highlighter.rs`       | `highlighter/`: `parse`, `compile`, `spans`, `query`, `injections`, `errors`, `allocator`, `parse_counter`                                                                                                                                                          | `sqeel`, `inbx` and `buffr` use `Highlighter`            |
| L4    | `hjkl-bonsai` `folds.rs`             | `folds/`: `marker`, `injections`                                                                                                                                                                                                                                    | the `include_str!` paths change                          |
| L5    | `hjkl-clipboard` `wayland_thread.rs` | `wayland_thread/`: `protocol`, `init`, `state`, `events`, `ops`, `io`, `tests.rs`                                                                                                                                                                                   | Linux only                                               |
| L6    | `hjkl-clipboard` `x11_thread.rs`     | `x11_thread/`: `events`, `serve`, `get`, `set`, `mime`, `tests.rs`                                                                                                                                                                                                  | Linux only                                               |
| L7    | `hjkl-buffer-tui` `render.rs`        | `render/`: `types`, `gutter`, `row`, `blame`, `overlays`, `folds`                                                                                                                                                                                                   | after T2. `BufferView` stays in `mod.rs`                 |
| L8    | `hjkl-syntax` `lib.rs`               | `types.rs`, `by_row.rs`                                                                                                                                                                                                                                             |                                                          |
| L9    | `hjkl-anvil` `installer.rs`          | `installer/`: `github`, `archive`, `packages`, `finalize`, `tests.rs`                                                                                                                                                                                               | `installer::` paths are public                           |
| L10   | `hjkl-app` `picker_git.rs`           | `picker_git/`: `commit`, `style`, `status`, `log`, `branches`, `stash`, `tags`, `remotes`                                                                                                                                                                           |                                                          |
| L11   | `hjkl-app` `git.rs`                  | `git/`: `status`, `changes`, `hunks`, `commands`, `blame`, `tests.rs`                                                                                                                                                                                               |                                                          |
| L12   | `hjkl-app` `config.rs`               | `config/`: `persist.rs`                                                                                                                                                                                                                                             | `include_str!("config.toml")` becomes `"../config.toml"` |
| L13   | `hjkl-mangler` `lib.rs`              | `range`, `formatters`, `probe`, `worker`                                                                                                                                                                                                                            |                                                          |
| L14   | `hjkl-menu` `lib.rs`                 | `builders.rs`                                                                                                                                                                                                                                                       |                                                          |
| L15   | `hjkl-picker` `source/rg.rs`         | `rg/`: `backend.rs` takes detection and output parsing                                                                                                                                                                                                              | `:grep` in the editor uses them                          |

## Cuts

After the moves. Each row is one slice, one function per commit.

| Slice | Function                                         | Lines      | Steps to cut at                                                                               |
| ----- | ------------------------------------------------ | ---------- | --------------------------------------------------------------------------------------------- |
| LC1   | `BufferView::render`                             | 542        | prefetch; row loop; rows past the end; end-of-line hints; cursor column; color column; guides |
| LC2   | `paint_row`                                      | 329        | resolve styles; paint cells; fill the rest                                                    |
| LC3   | `RgSource::enumerate`                            | 306        | one function per backend; feed results                                                        |
| LC4   | `hjkl-markdown` `parse`                          | 275        | one function per event family                                                                 |
| LC5   | `handle_event` (Wayland)                         | 219        | one function per object                                                                       |
| LC6   | `highlight_range*`, `highlight_with_injections*` | 180 to 203 | first pull out the shared steps (query, injections, merge), then each variant calls them      |
| LC7   | `render_viewport_ref`                            | 197        | check the cache; row starts; reparse; extend the span cache; signs                            |
| LC8   | `apply_rope` (comment markers)                   | 183        | seed; scan; emit                                                                              |
| LC9   | `complete_arg`                                   | 181        | one function per `ArgKind`                                                                    |
| LC10  | `popup` (completion)                             | 168        | size; place; draw                                                                             |
| LC11  | `install_github_locked`                          | 167        | resolve the URL; download and verify; extract; swap into place; link and record               |
| LC12  | `markdown-tui` `event`                           | 154        | one function per block kind                                                                   |
| LC13  | `dib_to_png`                                     | 153        | read the header; convert pixels; write chunks                                                 |
| LC14  | `run_formatter_with_timeout`                     | 150        | spawn; feed and read; wait; map the result                                                    |

`named_color` is a lookup table and stays whole.
