# Language servers get the text without its final newline

2027-01-02

`didOpen`, the full `didChange` and the change sent before `didSave` send
`content_joined()` (`apps/hjkl/src/app/lsp_glue/notify.rs`), which lacks the
newline that `:w` adds. A formatter that wants one inserts it at the end of the
last line, or returns the whole text with it, and the buffer gains an empty row
that is saved as a blank line. Found by reading, not reproduced.

Fix: send the text as `:w` would write it (`EolState::trailing_newline`) in all
three places, with a full sync when that answer changes (`:set noendofline`).
`apply_text_edits` then applies edits to the text with that newline and removes
one afterwards, whether or not a position counts it. It cannot be fixed there
alone: for a file the server read from disk, the same edit does mean a blank
line.

With that, `apply_text_edits` can also stop guessing how a text that ends in a
bare `\r` ended on disk; today it takes it for CRLF.
