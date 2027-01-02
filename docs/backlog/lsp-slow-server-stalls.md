# A slow language server stalls all the others

2027-01-02

Found by reading. `runtime::dispatch` awaits the `initialize` handshake (up to
`INITIALIZE_TIMEOUT`, 10 s) and `Server::shutdown` (up to `SHUTDOWN_GRACE`, 3 s)
inline, so no command for any server is handled meanwhile.

Fix: run both off the dispatch loop, keeping each server's commands in order.
