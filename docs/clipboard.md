# The clipboard library

Read this before changing `hjkl-clipboard`'s backends or releasing a change to
them.

## Scope

- The crate owns each platform's clipboard itself instead of using `arboard`: on
  Wayland `arboard`'s `set_text` returned `Ok` while the selection died when the
  process exited, or needed a keyboard focus a terminal program does not have.
- Not provided: change notification (`watch`), image formats other than PNG, and
  path translation between operating systems.
- On macOS a URI list is written only as `text/uri-list`, not as the deprecated
  `NSFilenamesPboardType`, so legacy-only apps do not see the files.

## Lifetimes and blocking

- The backend thread and the selection it owns live until the process exits, on
  purpose: dropping the last `Clipboard` releases neither.
- The first failure to start a backend is cached for the process.
- A Wayland read from another client runs on that one thread, so a large or slow
  one holds up every other operation until it ends or idles out
  (`PASTE_IDLE_TIMEOUT_MS`).
- No test drives the async methods against a real backend.

## Manual verification

Mock servers cannot stand in for a real compositor or clipboard manager. On each
environment below, `set` text, PNG and HTML and paste into a native app; `get`
text and PNG copied from one; `clear`, then check nothing pastes; and `set` text
and HTML, then check `available` lists both. On Linux repeat the text checks
with `Selection::Primary` and paste with a middle click.

| Environment                           | What it shows                        |
| ------------------------------------- | ------------------------------------ |
| Wayland: sway, KDE Plasma             | data control                         |
| Wayland: GNOME                        | no data control: OSC 52, write only  |
| X11 with klipper or GPaste            | persistence through `SAVE_TARGETS`   |
| X11 with no clipboard manager         | `SAVE_TARGETS` fails without hanging |
| macOS desktop session                 | `NSPasteboard`                       |
| Windows 10 or 11                      | Win32, with another app contending   |
| OSC 52 in a terminal (kitty, WezTerm) | write only, no read back             |
