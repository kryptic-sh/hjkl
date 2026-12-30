# Backlog

Open work only, one line per item: its title, linked to its file in this
directory, and its issue number if it has one. The commit that closes an item
deletes its file and its line.

## Waiting on the owner

- [Take the next update of the shared agent rules](agents-template-sync.md)
- [`:Anvil uninstall` keeps the checksum and can report a false success](anvil-uninstall.md)
- [CI compares the corpus with neovim only weekly](ci-compare-with-neovim.md)
- [`=` without a filetype is not vim's C-indenting](equals-without-filetype.md)
- [Filetype detection differs from neovim](filetype-parity.md)
- [Folds behave unlike nvim, and tests pin it](fold-differences.md)
- [The fuzz budget is one target for ten minutes a week](fuzz-budget.md)
- [`gj` / `gk` keep the whole-line column](gj-gk-screen-column.md)
- [Grammar loading does not recover](grammar-loading.md)
- [Decisions the kitty keyboard plan needs](kitty-plan-decisions.md)
- [`:normal` and macros decode key notation](macro-key-notation.md)
- [Two modeline scanners that differ](modeline-scanner.md)
- [Neovim 0.13 fails eight corpus tiers](neovim-013-corpus.md)
- [Nix: nixpkgs, a binary cache and CI's store](nix-distribution.md)
- [Dependency majors waiting for a decision](pending-major-updates.md)
- [Where the publish secrets live](publish-secrets-environment.md)
- [Pin CI's runner images, or not](runner-images.md)
- [The trash directory grows without bound](trash-reaper.md)
- [Differences from vim the owner has not confirmed](vim-differences.md)
- [Saving fails while another Windows process holds the file](windows-atomic-save.md)
- [A Windows paste keeps CRLF](windows-clipboard-crlf.md)
- [YAML `run:` blocks are not folded or highlighted](yaml-injections.md)

## Next

## Editor and vim behaviour

- [Action and menu needs have no walk or exhaustiveness check](action-needs-coverage.md)
- [`\|` is not unescaped in `:set`/`:map`, and `<Bar>` has no key tag](bar-unescape-and-bar-tag.md)
- [Colour depth for the editor, on `capr`](colour-depth-capr.md)
- [Completion resolves every name even for an empty prefix](completion-on-empty-prefix.md)
- [Migrate cursor writes to `Editor::move_cursor`](cursor-move-migration.md)
- [Dispatch canonicalises through `hjkl-ex` twice](dispatch-resolves-twice.md)
- [`.` differs from nvim in a few shapes](dot-repeat-gaps.md)
- [Ex commands that scroll may pull the cursor back](ex-scroll-cursor-pullback.md)
- [Ragged edges in the command expand rules](expand-rule-edges.md)
- [Fold memo goes stale for `foldmarker` and `foldlevelstart`](fold-memo-stale-settings.md)
- [`foldopen` lacks `quickfix` and `tag`](foldopen-classes.md)
- [`:GitBlame`'s unreadable-name guard is not a table need](gitblame-needs-guard.md)
- [`:global`/`:vglobal` run only five inner commands, and `:|` is dropped](global-inner-commands.md)
- [Columns and rendering work per char, not per grapheme](grapheme-columns.md)
- [Without ripgrep, `:grep` searches ignored files](grep-fallback-ignores.md)
- [Headless `set_content_undoable` drops the undo step](headless-set-content-loses-undo.md)
- [Host command entries mix unrelated families in one file](host-command-table-split.md)
- [Code-block background: edges of the full-row fill](indented-fence-tint.md)
- [Auto-wrap and comment continuation are partial](insert-wrap-formatoptions.md)
- [The line model cannot hold some of vim's lines](line-model.md)
- [The bar rule for `:make`/`:lmake` against the pinned neovim](make-bar-rule-0125.md)
- [A recording keeps only `@` from `@a`](macro-recording-drops-register.md)
- [Counts in macros and mapping rhs are dropped or misapplied](macro-count-prefixes.md)
- [Edges of mapping replay through the key route](mapping-replay-edges.md)
- [`lopen` on an empty location list prints an info, not E776](lopen-empty-message.md)
- [The needs gate refuses some commands vim allows](needs-over-refusals.md)
- [`:new` and `:vnew` ignore their file argument](new-window-ignores-arg.md)
- [`+/pat` initial search compiles the raw pattern](plus-search-pattern.md)
- [A few keys still break a prompt's line and lose the rest](prompt-line-breaks.md)
- [Glued `:r!cmd` and `:read!cmd` are rejected](read-bang-glued.md)
- [RPC key input misses some key-notation tags](rpc-input-key-notation.md)
- [Quit, tab and command-line window: gaps against vim](quit-and-tab-gaps.md)
- [`:q` with more than one slot closes the buffer instead of quitting](quit-closes-buffer-on-multi-slot.md)
- [`bufnr('pattern')` over RPC matches substrings](rpc-bufnr-pattern.md)
- [Paths in the RPC modes: small gaps](rpc-path-gaps.md)
- [Save commands: gaps against vim](save-command-gaps.md)
- [Saving no longer guarantees a settled tree](save-settles-assumption.md)
- [`s` with no match warns instead of E486](search-no-match-warn-severity.md)
- [The app search prompt drops search offsets and `wrapscan` sync](search-prompt-offsets.md)
- [Search patterns do not support `\zs` and `\ze`](search-zs-ze.md)
- [A refused `:s///c` still updates the repeat state](substitute-confirm-repeat-state.md)
- [Host `:set` options are not in the registry](set-host-options.md)
- [The explorer and `q:` ignore the config's options](special-window-options.md)
- [Split refusals report at Info, so RPC answers success](split-refusal-info-severity.md)
- [Tab-bar clicks ignore the filetype icon](tab-bar-click-ranges.md)
- [Text objects and sentence motions: gaps against vim](text-object-gaps.md)
- [A visible unfocused split goes unhighlighted after an LSP reset](unfocused-split-reset-unhighlighted.md)
- [Per-window `foldmethod` re-derives shared folds on focus](window-foldmethod-refocus.md)
- [`home_dir()` in `hjkl-xdg`, then its own repository](xdg-home-dir.md)

## Libraries and robustness

- [Clipboard backends: hardening](clipboard-hardening.md)
- [Backward-compatibility leftovers](compat-leftovers.md)
- [Deferred refactors and cleanups](deferred-refactors.md)
- [Engine and editor: fragile spots](engine-hardening.md)
- [Injected folds and query edge cases](injected-folds-and-query-edges.md)
- [File, watcher and install I/O: fragile spots](io-hardening.md)
- [Command outcome diffs a capped bus history](outcome-observes-bus-history.md)
- [Downloaded grammars are compiled and loaded unverified](remote-grammar-verification.md)
  (#314)
- [Scratch reset leaves the settle generations behind](reset-slot-gens.md)
- [Costs nobody has measured](unmeasured-performance.md)
- [A Wayland paste can get nothing](wayland-paste-fd.md)

## CI and releases

- [Dead reference links in the changelogs](changelog-dead-links.md)
- [Toolchain settings and checks left behind](ci-tooling-leftovers.md)
- [The `.deb` declares the wrong glibc](deb-glibc.md)
- [Dependency advisories, and no `cargo audit` in CI](dependency-advisories.md)
- [Run only the CI jobs a pull request needs](scope-pr-ci-jobs.md)
- [The weekly benches fail, and no release reads the Cron run](weekly-cron.md)

## Tests and coverage

- [The clipboard's manual checks have no recorded run](clipboard-manual-matrix.md)
- [Tests that have failed once for no found reason](flaky-tests.md)
- [Start `docs/known-issues.md`](known-issues-doc.md)
- [The needs walk has gaps](needs-walk-gaps.md)
- [Oracle and fuzzer: open divergences and uncovered behaviour](oracle-and-fuzzer-gaps.md)
- [Replay exit guards have no test](replay-exit-guards-untested.md)
- [Code no review or audit has read closely](review-coverage-gaps.md)
- [Tests that depend on, or leave files in, the user's directories](tests-leave-files.md)
- [Tests and settings that check nothing](tests-that-check-nothing.md)

## Platforms

- [Anvil cannot install anything on Windows](anvil-windows-install.md)
- [Claims and paths only a real machine can check](real-machine-checks.md)
