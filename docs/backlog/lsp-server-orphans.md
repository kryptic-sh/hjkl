# Language servers can outlive the editor

2027-01-02

Found by reading, not reproduced. `LspManager::shutdown` waits 2 s in all, while
`ShutdownAll` shuts the servers down one after another and gives each
`SHUTDOWN_GRACE` (3 s) before killing it. A server that ignores `exit` and the
end of its input is still running when the process exits, and `kill_on_drop`
does not run then.

Fix: shut them down together, within a grace period shorter than the manager's
wait, with a test using a server that ignores both.
