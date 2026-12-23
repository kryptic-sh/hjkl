# `home_dir()` in `hjkl-xdg`, then its own repository

2026-12-04

Asked by the owner.

- Add `pub fn home_dir() -> Result<PathBuf, Error>` reading a non-empty absolute
  `$HOME`, then `%USERPROFILE%` on Windows, then `std::env::home_dir()`, and use
  it instead of `dirs::home_dir()`. Windows tests can then isolate `$HOME` paths
  with environment variables, and the `dirs` dependency chain goes.
- Extract `hjkl-xdg` into its own repository and release cycle, for
  `hjkl-config`, hjkl, hrdr, tmxr, gpur and hudr. Deferred until hudr ships its
  first version on `std::env`.
