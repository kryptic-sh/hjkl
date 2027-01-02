# The app search prompt drops search offsets and `wrapscan` sync

2026-12-31

The app search prompt (`commit_search` in `apps/hjkl/src/app/prompt/search.rs`)
compiles patterns through `hjkl_engine::search::resolve_case_mode` like the
engine's `Editor::push_search_pattern`, but unlike the engine's search FSM
(`crates/hjkl-vim/src/search_prompt.rs`) it does not split a trailing search
offset (`/pat/e`, `/pat/+1`, `/pat/s-2`) from the text, so `/\<pat\>/e` searches
for the literal `/e` suffix, and it does not sync `SearchState::wrap_around`
from `wrapscan`.

Fix: share the offset split (`split_search_offset` in `hjkl-vim`) or move it to
`hjkl-engine::search`, apply it in `commit_search`/`live_preview_search`, and
set `wrap_around` from the setting as `push_search_pattern` does; tests belong
in `apps/hjkl/src/app/tests/prompt.rs` and the oracle corpus.
