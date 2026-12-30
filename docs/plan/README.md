# Plans

What we intend to build and in what order. Open findings and deferred work live
in [the backlog](../backlog/README.md).

- [Full kitty keyboard protocol](./kitty-keyboard.md) — in progress: phase 3
  (the move to ttyr) done 2026-11-11.
- Nix support — done 2026-11-17: flake, NixOS and home-manager modules, and the
  `Nix` workflow (issue #324).
- [Refactor: file sizes, seams, names and idiom](./refactor.md) — in progress
  (approved 2026-12-26): test files (T1–T6), engine and vim (E1a–E17, EC1–EC18)
  and libraries (L1–L15, LC1–LC14) done. The overview.
- Refactor: test files — done 2026-12-29: slices T1 to T6.
- [One seam for every command](./command-seam.md) — in progress (2026-12-30):
  C1–C4 (settle, outcome, origin, one command table) and C5a (needs gate) done;
  C5b–C5c and C6–C9 remain. Asked by the owner 2026-12-26.
- Refactor: engine and vim — done 2026-12-29: slices E1a–E17 and cuts EC1–EC18.
- Refactor: libraries — done 2026-12-30: moves L1–L15 and cuts LC1–LC14.
- [Refactor: the editor](./refactor-app.md) — planned.
- [Startup speed](./startup-speed.md) — planned, after the refactor (asked by
  the owner 2026-12-26).
