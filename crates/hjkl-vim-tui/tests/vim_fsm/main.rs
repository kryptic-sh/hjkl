//! FSM-driving tests for the vim FSM via `hjkl_vim_tui::handle_key`.
//! Relocated from `hjkl-vim/tests/vim_fsm.rs` as part of #162 phase 3
//! (dropped `hjkl-vim`'s `crossterm` feature gate).

mod controller;
mod folds;
mod harness;
mod indent;
mod insert;
mod marks_jumps;
mod motions;
mod operators;
mod registers;
mod search;
mod text_objects;
mod undo;
mod viewport;
mod visual_block;
