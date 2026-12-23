# Docs that claim things the code does not do

2026-12-23

- `CONTRIBUTING.md` and `README.md` say `#![deny(missing_docs)]` is enforced on
  `hjkl-engine`; nothing sets it.
- The path comments in `crates/hjkl-app/src/config.toml` and "Platform paths" in
  `crates/hjkl-config/README.md` give native macOS and Windows directories, but
  `config_path` uses XDG on every OS.
