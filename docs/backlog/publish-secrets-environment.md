# Where the publish secrets live

2026-12-14

`AUR_SSH_KEY`, `BREW_SSH_KEY` and `SCOOP_SSH_KEY` are organisation secrets, and
the `release` environment holds no secrets (names checked through the API,
2026-12-23). `CARGO_REGISTRY_TOKEN` is an organisation secret too. The
`aur-bin`, `brew-tap` and `scoop-bucket` jobs already run in that environment,
so moving a secret into it needs no job change, only the removal of the "moves
to a `release` environment secret" wording from their comments in `ci.yml`. The
owner sets the secrets. Whether they move is undecided.

Options: move the keys into the environment, or keep them on the organisation.

Recommendation (not an answer): move them: the three jobs that read them already
run in `release`, which admits only `v*` tags, so no other workflow run could
reach the keys.
