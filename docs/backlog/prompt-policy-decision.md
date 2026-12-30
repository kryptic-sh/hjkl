# What a command does when it needs a prompt it cannot show

2026-12-30

`docs/plan/command-seam.md` C6 makes `Origin` decide whether a prompt may be
shown (`Typed`/`Mapping` yes; `Script`/`Internal`/`Rpc` no — `:cdo`, `-c`,
picker/explorer/menu callers and `nvim_command`/`nvim_exec2` have no one to
answer). Upstream has no clean behaviour to copy: `nvim --headless` and
`nvim_command("s/a/b/c")` hang waiting for input, `nvim -es` consumed the next
script line as the answer (one probe).

Decisions needed before C6c:

1. **When a prompt is needed but the origin cannot show it** — options: report
   an error and leave the buffer unchanged
   (`E: :s///c needs a prompt that <origin> cannot show`; becomes the RPC error
   via `Outcome.error`); accept all matches silently (changes text without
   consent); skip the matches without an error (hard to notice). Recommended:
   error and leave the buffer unchanged.
2. **Does a mapping (`Origin::Mapping`) count as able to prompt?** A replayed
   mapping's keys could answer a prompt, but macro/`@:` replay is `Internal`
   today and C8 unifies the key routes; pick whether `Mapping` prompts now or
   stays non-prompting until C8.
3. **`pending_disk_change` in a non-interactive session** (`--nvim-api`,
   `--embed`, `--headless`): keep the prompt pending (never answered), reload
   automatically, or report an error. No precedent in the code.

C6a (the `run` seam and key-action routing) does not depend on these answers.
