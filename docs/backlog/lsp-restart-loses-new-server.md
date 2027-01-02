# `:LspRestart` probably loses the server it just started

2027-01-02

Found by reading, not reproduced. `restart_lsp` detaches and attaches the
buffer, so the runtime shuts the old server down and starts a new one under the
same `ServerKey`. The old one's `ServerExited` event then reaches the app, which
drops the key's `lsp_state` and sends `server_exited(key)`, and the runtime
removes the new server and its buffers.
`a_restarted_server_is_sent_the_final_newline` does not see it, since it drains
no events after the restart.

Fix: give each spawned server an id of its own and ignore an exit whose id is
not the current one, with a test that drains the events after a restart.
`hjkl-lsp` is published, so a changed event is a breaking entry.

Related: `Server::shutdown` says that dropping `stdin_tx` closes the channel,
but the stdout task holds a clone, so the child's stdin stays open and a server
that waits for its end is killed after `SHUTDOWN_GRACE`.
