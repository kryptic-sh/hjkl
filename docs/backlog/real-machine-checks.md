# Claims and paths only a real machine can check

2026-07-27

Windows:

- The PTY suite is Unix-only (ConPTY cursor reads return 0,0), so nothing drives
  a real console end to end; conhost and ARM64 are untried, and a non-US layout
  was tried only in ttyr's reader.
- Windows paste was driven end to end only under tmxr's ConPTY, not Windows
  Terminal. A paste whose end marker is lost swallows keys up to ttyr's paste
  cap.
- `hjkl-fs`'s directory-symlink branch in `remove_path_all` has no test (needs
  Developer Mode).
- `comment_and_filter_range.rs` and `is_tool_installed_returns_true_for_sh` need
  POSIX tools on `PATH`; `shell_range_filter_sorts_lines` and the `~\`
  completion case are Unix-only.
- The clipboard backend: no test can fail an allocation or see a block freed
  after `SetClipboardData` took it; the real round trip is `#[ignore]`d. A
  holder that opens the clipboard with a real window handle was not tried.
- `hjkl-bonsai` accepts `cc` from 1.2.1, and only the locked 1.15.0 was run for
  MSVC grammar builds.

Nix:

- That `/usr/bin/cc` and `/usr/bin/git` are stubs on a Mac without the Command
  Line Tools, as the README says.
- No `:Anvil install` has run on NixOS: its refusal of prebuilt binaries is
  tested only on `/etc/os-release` text and `NIX_LD`. Other distro ids are not
  detected, and an npm or pip package with a native binary could still fail.
