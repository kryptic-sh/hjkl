# Downloaded grammars are compiled and loaded unverified

2026-07-23

Issue #314. `hjkl-bonsai` fetches grammars, compiles them with `$CC`/`$CXX` and
`dlopen`s them. The manifest pins `git_url` and `git_rev`, with no signature or
artifact hash. It is not remotely reachable, as the manifest is compiled in. A
signature or hash-pinning design comes before code.
