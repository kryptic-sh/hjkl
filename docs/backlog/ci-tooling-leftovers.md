# Toolchain settings and checks left behind

2026-08-18

- `rustfmt.toml` says edition 2021 while the workspace is 2024, so a bare
  `rustfmt <file>` (an editor) reads 2021. Set it to 2024.
- `ci.yml`'s `no_std` job sets up its own toolchain and cache; use
  `kryptic-sh/actions/rust-setup` with `targets: wasm32-unknown-unknown`.
- There is no wasm size budget: the weekly `wasm_size` job only checks that
  `hjkl-engine` compiles for that target. A budget needs a real wasm artifact (a
  binary or `cdylib`) whose exports are what is measured, not a check that skips
  when the file is missing.
