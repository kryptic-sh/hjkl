# hjkl-config

Shared TOML config loader for hjkl-based apps — XDG path resolution, span-aware
parse errors, optional validation hook.

[![CI](https://github.com/kryptic-sh/hjkl/actions/workflows/ci.yml/badge.svg)](https://github.com/kryptic-sh/hjkl/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/hjkl-config.svg)](https://crates.io/crates/hjkl-config)
[![docs.rs](https://img.shields.io/docsrs/hjkl-config)](https://docs.rs/hjkl-config)
[![MSRV](https://img.shields.io/badge/MSRV-1.95-blue.svg)](Cargo.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/kryptic-sh/hjkl/blob/main/LICENSE)

Part of the [hjkl monorepo](https://github.com/kryptic-sh/hjkl) — a vim-modal
editor in Rust.

Implements one of the few cross-cutting patterns shared by every hjkl-family
app: read a `config.toml` from the XDG config dir, fall back to in-memory
defaults when the file is missing, and surface parse errors with
line/column/snippet context. Loading never creates a file; `write_key_at` is the
opt-in way to write one.

## Status

Pre-1.0. Public API is small and stable; expect additive changes (env-var
overlay, CLI merge helpers, `notify`-based reload watcher) on minor bumps.

## Usage

```bash
cargo add hjkl-config
cargo add serde --features derive
```

```rust,no_run
use hjkl_config::{AppConfig, load};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
struct MyConfig {
    greeting: String,
    count: u32,
}

impl AppConfig for MyConfig {
    const APPLICATION: &'static str = "myapp";
}

let (cfg, source) = load::<MyConfig>().expect("load config");
println!("loaded from {:?}: {}", source, cfg.greeting);
```

The `MyConfig::default()` value is returned with `ConfigSource::Defaults` when
no file exists on disk. Otherwise the file at
`$XDG_CONFIG_HOME/myapp/config.toml` (default `~/.config/myapp/config.toml`) is
parsed.

## What's here

- **`AppConfig`** trait — declare `APPLICATION` (required, the directory name
  under each XDG base) plus optionally `FILE` (default `config.toml`).
- **`load::<C>()`** — XDG load with `Default`-on-missing, never writes to disk.
- **`load_from::<C>(path)`** — explicit path load (used for `--config <PATH>`
  flags and tests).
- **`load_layered::<C>(defaults_toml)`** — parses the bundled defaults, then
  deep-merges the user file over them: tables merge key by key, scalars and
  arrays are replaced.
- **`load_layered_from::<C>(defaults_toml, path)`** — the same over an explicit
  file, which must exist.
- **`config_path::<C>()`** — the full path of `C`'s file, without loading.
- **`config_dir(app)` / `data_dir(app)` / `cache_dir(app)`** — the XDG
  directories for an application name.
- **`write_key_at(path, dotted_path, value)`** — sets one key (such as
  `"editor.leader"`) in a TOML file. Only the value's bytes change: comments,
  spacing, line endings and a byte-order mark stay, though comments inside a
  rewritten array or inline table go with it. Creates the file and its parent
  directories if missing, writes atomically through a symlink, and refuses a
  read-only file.
- **`ConfigError`** — `NoHomeDir`, `Io`, `Write`, `ReadOnly`,
  `Parse { path, line, col, message, snippet }`, `Invalid`. Non-exhaustive.
- **`ConfigSource { File(PathBuf), Defaults }`** — log-friendly tag for whether
  the loaded value came from disk.
- **`Validate`** trait — opt-in hook with consumer-defined error type. `load`
  does not call it; consumers invoke `cfg.validate()` themselves.
- **`ensure_range` / `ensure_non_zero` / `ensure_one_of` /
  `ensure_non_empty_str`** — field checks for a `Validate` impl, returning
  **`ValidationError`**.

## Platform paths

The layout is the same on Linux, macOS and Windows; the native macOS and Windows
directories are not used. Resolved via [`hjkl-xdg`]:

| Function     | Directory                | Default                |
| ------------ | ------------------------ | ---------------------- |
| `config_dir` | `$XDG_CONFIG_HOME/<app>` | `~/.config/<app>`      |
| `data_dir`   | `$XDG_DATA_HOME/<app>`   | `~/.local/share/<app>` |
| `cache_dir`  | `$XDG_CACHE_HOME/<app>`  | `~/.cache/<app>`       |

`config_path` is `FILE` inside `config_dir`. A variable that is unset, empty or
not an absolute path is ignored in favour of the default. `~` is `$HOME` on Unix
(the password database when that is unset or empty) and the user profile folder
on Windows. With no home directory to fall back on, these functions return
`ConfigError::NoHomeDir`, and `load` and `load_layered` use the defaults.

## Documentation

[docs.rs/hjkl-config](https://docs.rs/hjkl-config)

## Contributing

See the
[monorepo CONTRIBUTING guide](https://github.com/kryptic-sh/hjkl/blob/main/CONTRIBUTING.md).

## License

MIT — see [LICENSE](https://github.com/kryptic-sh/hjkl/blob/main/LICENSE).

[`hjkl-xdg`]: https://docs.rs/hjkl-xdg
