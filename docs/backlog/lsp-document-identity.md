# A file can have several buffers and stale documents

Filed 2027-01-02.

- `:saveas` and `:file` rename a buffer without closing and opening its LSP
  document, so the server keeps the old URI (`mark_slot_written` and
  `ExEffect::RenameBuffer`; `retarget_slot_file` does it right for the
  explorer).
- `:sp file`, `:tabnew file` and a file named twice open a second, independent
  buffer for a file that is already open; vim has one buffer. Both are attached
  to one server document, which holds the text of the buffer sent last
  (`open_tab`, `open_new_slot`). An edit for the other buffer is refused when
  their texts differ; diagnostics and positions are still those of the buffer
  sent last, whichever shows them, and closing either closes the document.
- A server's edit that is refused can leave in the buffer list the files it
  opened to check them (`edit_targets`).
