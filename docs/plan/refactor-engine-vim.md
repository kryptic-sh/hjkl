# Refactor: engine and vim

**Status: planned, not started (2026-12-23).** Part of
[the refactor](./refactor.md), which holds the rules, checks and silent
breakage.

Covers `hjkl-engine`, `hjkl-vim` and `hjkl-buffer`. All three are published, so
every public item keeps its path.

## Moves

Each row is one slice. The inline tests of a file move with the code they test.

| Slice | Source                       | Modules                                                                                                                                                                                                                | Watch                                                                                                          |
| ----- | ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| E1a   | `engine/editor.rs`           | `editor/`: `content_edits`, `settings`, `marks` (with `MarkJump`), `registers`, `search` (with `SearchBank`), `jumps` (jump list), `changes` (change list, `ChangeBank`), `abbrevs`                                    | `Editor` and its fields stay in `mod.rs`. `formatter.rs` reads this file by path                               |
| E1b   | `engine/editor/mod.rs`       | `history` (with `UndoGroup`), `viewport`, `cursor`, `folds`, `syntax_spans`, `selections`, `content` (text access and replacement), `discipline` (with view mode and blame), `filter`, `comment`, `snapshot`, `mutate` | `snapshot`, `snapshot_marks` and `restore_marks` are `pub(super)`; in a child module that must be `pub(crate)` |
| E2    | `engine/types.rs`            | `types/`: `options`, `host`, `buffer_traits` (with the sealed traits), `selection`, `style`, `input`, `snapshot`, `error`                                                                                              | keep every `types::*` path                                                                                     |
| E3    | `engine/motions.rs`          | `motions/`: `horizontal`, `vertical`, `word`, `paragraph`, `brackets`, `viewport`                                                                                                                                      | public module. `editor_behavior.rs` reads this file by path                                                    |
| E4    | `engine/substitute.rs`       | `substitute/`: `parse`, `replacement`, `apply`                                                                                                                                                                         |                                                                                                                |
| E5    | `engine/search.rs`           | `search/`: state stays, `pattern` takes the vim-to-Rust translation                                                                                                                                                    |                                                                                                                |
| E6    | `engine/buffer_impl.rs`      | `fold_providers.rs`                                                                                                                                                                                                    |                                                                                                                |
| E7    | `vim/editor_ext.rs`          | `editor_ext/`: `mod.rs` keeps the trait, `editor_impl.rs` the one `impl` block                                                                                                                                         | one trait `impl` cannot be split over files                                                                    |
| E8    | `vim/normal.rs`              | `normal/`: `visual`, `pending`, `brackets`, `sneak`, `macros`                                                                                                                                                          |                                                                                                                |
| E9    | `vim/vim/text_object.rs`     | `text_object/`: `sentence`, `tag`, `quote`, `bracket`, `paragraph`; `abbrev.rs`                                                                                                                                        | crate-private module. See the `vim/mod.rs` note below                                                          |
| E10   | `vim/vim/command.rs`         | `number.rs`, `join.rs`, `paste.rs`                                                                                                                                                                                     | `MAX_PASTE_BYTES` stays re-exported                                                                            |
| E11   | `vim/vim/motion.rs`          | `motion/`: `parse`, `execute`, `apply`, `screen`, `search`, `find_bracket`                                                                                                                                             | `parse_motion` stays re-exported                                                                               |
| E12   | `vim/vim/visual_ops.rs`      | `block_ops.rs`, `replace.rs`                                                                                                                                                                                           | `charwise_visual_range` stays re-exported                                                                      |
| E13   | `vim/vim/text_object_ops.rs` | `reflow.rs`, `indent.rs`, `case.rs`; the text-object entry points join `text_object`                                                                                                                                   | after E9                                                                                                       |
| E14   | `vim/vim/comment.rs`         | `insert_session.rs`                                                                                                                                                                                                    |                                                                                                                |
| E15   | `vim/vim/bridges.rs`         | insert entry to `insert_entry.rs`; delete, substitute and to-end-of-line to `delete.rs`; the rest to `jumplist`, `range_ops`, `visual` and `entry`                                                                     | after E10, so paste items have their home                                                                      |
| E16   | `buffer/buffer.rs`           | `rope.rs` for the `rope_line_*` helpers; `buffer/` with `undo`, `marks` and `changes` `impl` blocks                                                                                                                    | the helpers are public                                                                                         |
| E17   | `buffer/undo.rs`             | `undo/`: `delta`, `tree`, `walk`, `prune`, `serial`, `tests.rs`                                                                                                                                                        | the serialised form is on disk in undo files; the move must not touch it                                       |

In the Source column, `engine/`, `buffer/` and `vim/` mean the `src/` directory
of that crate, so `vim/vim/` is `crates/hjkl-vim/src/vim/`. New module paths are
beside their source file.

E9 to E15: each new file under `vim/vim/` needs its `pub(crate) mod` line and
its `pub(crate) use name::*;` glob line in `vim/mod.rs`.

## Cuts

After the moves. Each row is one slice, one function per commit.
`paragraph_text_object` (151 lines) is left unless E9 shows a clear step.

| Slice | Function                                                                        | Lines         | Steps to cut at                                                                                                        |
| ----- | ------------------------------------------------------------------------------- | ------------- | ---------------------------------------------------------------------------------------------------------------------- |
| EC1   | `step_normal`                                                                   | 748           | count digits; pending dispatch; visual entry and switch; block keys; visual operators; control keys; motions; prefixes |
| EC2   | `apply_motion_cursor_ctx`                                                       | 413           | one function per motion family                                                                                         |
| EC3   | `replay_last_change`                                                            | 329           | one function per `LastChange` variant                                                                                  |
| EC4   | `visual_text_obj_extend_counted`                                                | 328           | move the body to `vim/vim/visual_text_object.rs`, then cut per object                                                  |
| EC5   | `content_edits_from_buffer_edit`                                                | 319           | one function per `Edit` variant                                                                                        |
| EC6   | `finish_insert_session`                                                         | 302           | one function per `InsertReason`; record the change                                                                     |
| EC7   | `Options::set_by_name`                                                          | 285           | parse the value; one set of arms per option group                                                                      |
| EC8   | `visual_operator_body`                                                          | 277           | by visual mode, then by operator                                                                                       |
| EC9   | `pending::step`                                                                 | 240           | one function per `PendingState`                                                                                        |
| EC10  | `mutate_edit`                                                                   | 222           | refuse; apply; shift marks, selections and folds; record the change                                                    |
| EC11  | `apply_after_g`                                                                 | 202           | case operators; motions; the rest                                                                                      |
| EC12  | `apply_substitute`                                                              | 196           | collect matches; apply; rebase marks; report                                                                           |
| EC13  | `insert_char_bridge`                                                            | 194           | abbreviation and wrap; step over a closer; replace; autopair; plain insert                                             |
| EC14  | `apply_motion_kind`                                                             | 192           | one function per motion kind                                                                                           |
| EC15  | `visual_paste`, `do_paste`                                                      | 184, 182      | read the register; by paste kind; place the cursor                                                                     |
| EC16  | `apply_op_with_motion`, `operator_over_range_body`, `operate_over_motion_range` | 184, 175, 168 | range; adjust for linewise; run                                                                                        |
| EC17  | `handle_after_op`                                                               | 177           | by key class                                                                                                           |
| EC18  | `insert_newline_bridge`                                                         | 154           | pair; code fence; comment or indent; insert                                                                            |

While cutting, a `_` arm on one of our own enums is spelled out where a new
variant would need a decision.
