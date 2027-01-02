# The explorer and `q:` ignore the config's options

2026-12-27

The explorer (`explorer/pane.rs`) and the command-line window
(`prompt/cmdline_window.rs`) build their buffer from `Settings::default()`, not
from the user's config. `:set` with one of them focused saves that window's
value (`persist_set_options`), so `:set fo+=j` there replaces a custom
`formatoptions` in `config.toml`: with `"ro"` it writes `"troj"`. Read in the
code, not run.

It would take building both from the configured options, then overriding what
each window needs, with a test that a `:set` there saves what a normal buffer
saves under a config that isn't the default.
