# `:s` with no match warns instead of E486

2026-12-30

Substitute with no match pushes a Warn ("Pattern not found",
`ex_dispatch/effects.rs`, and `start_confirm_substitute` for `:s///c`) while vim
raises `E486: Pattern not found`. Since `Outcome` derives `error` from
Error-severity messages, `nvim_command("s/zzz/yyy/")` returns success where nvim
errors. The oracle corpus case for `:s/xyz/bar/` passes today only because of
this severity.

Fix: push the substitution failure at Error severity with the E486 text, check
the oracle case and any tests asserting the Warn, and keep the "Pattern not
found" wording where vim shows it via `:s` without `e`.
