# Nix: nixpkgs, a binary cache and CI's store

2026-11-17

- **Not in nixpkgs.** Every other channel updates on each tag; Nix users have
  only the flake. A `NixOS/nixpkgs` pull request
  (`pkgs/by-name/hj/hjkl/package.nix`) names a maintainer, which is the owner's
  call.
- **No binary cache.** `nix run` compiles hjkl and its dependencies. A Cachix
  cache fed by the `Nix` workflow needs an account, a token secret and the
  public key in the README.

Related: the package puts `git` and a C compiler on hjkl's `PATH` for grammars
compiled at run time. Prebuilding grammars into the store would drop both, at
the cost of a much longer build.

Options: for users, nixpkgs, a Cachix cache, both or neither; for CI, cache the
store or not.

Recommendation (not an answer): submit to nixpkgs first, as it needs no account
or token in this repository, and leave the CI store uncached while `nix.yml`
blocks no release.

CI caches no Nix store: the jobs took 4 to 10 minutes cold on 2026-11-17, and
the repository's Actions cache was full of the Rust caches the release jobs use.
