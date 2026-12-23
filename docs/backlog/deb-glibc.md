# The `.deb` declares the wrong glibc

2026-12-23

`[package.metadata.deb]` sets no `depends`, so cargo-deb takes the list from the
build host: the published 0.47.0 amd64 package asked for `libc6 (>= 2.34)`,
which Debian 10 and 11 and Ubuntu 20.04 refuse, and arm64 declared nothing. The
binaries need 2.28. Set `depends = "libc6 (>= 2.28)"` in `apps/hjkl/Cargo.toml`,
as tmxr does, with a `Fixed` changelog entry, and read `Depends` in both CI
artifacts.
