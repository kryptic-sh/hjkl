# Buffers are not reattached after a server crash

2027-01-02

Found by reading. When a language server crashes, the runtime drops it and its
buffers, and nothing attaches them again until "Restart LSP" or a reopen. One
attached between the crash and the app's `drain_lsp_events` is recorded under
the dead server and dropped with it (`handle_attach`, `handle_server_exited`).
The old server's diagnostics also stay until a new one publishes.

Open: respawn and reattach automatically, with a limit for a server that keeps
crashing, or say that it stopped.
