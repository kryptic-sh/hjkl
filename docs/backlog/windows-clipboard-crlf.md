# A Windows paste keeps CRLF

2026-09-15

`read_clipboard` (`apps/hjkl/src/host/mod.rs`) passes `CF_UNICODETEXT` through,
so `"+p` of text from a Windows app inserts rows ending in `\r` (read, not run).

Options: normalise on read, or keep the bytes.

Recommendation (not an answer): normalise on read: `handle_paste` already does
it for a terminal paste, so the two pastes would agree.
