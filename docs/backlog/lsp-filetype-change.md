# `:set ft=` keeps a buffer on its old language server

2027-01-02

Found by reading. `apply_live_filetype_set` only calls `lsp_attach_buffer`, and
the runtime ignores an attach for a buffer it already holds, so the buffer stays
with the old language's server.

Fix: detach before attaching when the server key changes, which also records the
new key in the slot. Replace the record too for a buffer whose old server is
gone: after a crash or a failed start, `:set ft=` attaches it elsewhere while
the record keeps the old key. Test it by changing the filetype of an attached
buffer.
