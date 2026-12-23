# Pin CI's runner images, or not

2026-08-04

The sibling repos run `ubuntu-26.04`; hjkl uses `ubuntu-latest` in `ci.yml` and
`cron.yml`, except `vim_compat`, pinned to `ubuntu-24.04` so that glibc and apt
packages do not move under the oracle. Its neovim is pinned by the install step,
not by the image. Pinning `ci.yml` changes glibc and every apt package the
matrix installs, so decide it for both workflows at once.

Options: pin both workflows, or keep `ubuntu-latest`.

Recommendation (not an answer): keep `ubuntu-latest`: what a pin would protect
is pinned already, the released glibc floor by the zigbuild target and the
oracle's neovim by its install step.
