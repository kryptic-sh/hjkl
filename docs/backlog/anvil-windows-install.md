# Anvil cannot install anything on Windows

2026-09-15

Deferred by the owner. The final link (`atomic_symlink`) is unsupported off
Unix, and the GitHub path has already moved the package, leaving it without a
bin link or `.rev`. Also: binaries are looked up without `.exe`; `npm` must be
resolved to `npm.cmd`; pip uses `python3` and `venv/bin` instead of `Scripts`;
`anvil.toml` has no `x86_64-pc-windows-msvc` entries, and some upstream asset
names differ. Needs a copy or hard-link fallback, `EXE_SUFFIX`, a launcher
choice, manifest entries with hashes, and the installer tests un-gated from
Unix. Confirmed by reading.
