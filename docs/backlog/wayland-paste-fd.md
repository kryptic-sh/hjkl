# A Wayland paste can get nothing

2026-08-18

`dispatch_events` (`hjkl-clipboard` `wayland_thread/events.rs`) takes a file
descriptor for any opcode-0 event, but `offer`, `global` and `done` share that
opcode with `send`. A queued one read before a `send` takes its descriptor and
closes it. Check the object id against the live source ids.
