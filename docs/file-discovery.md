# What the explorer and searches list

Read this before changing the explorer, the pickers or `:grep`. The policy is in
`hjkl_fs::project`; these look like it failing and are not.

- `.gitignore` applies only inside a git repository, as in ripgrep: with no
  `.git` above the root, ignored paths are listed and searched. `.ignore` files
  apply everywhere.
- `I` in the explorer reveals ignored entries, so it is the one place a visible
  path is not found by the pickers or `:grep`.
- `explorer.width` is saved as soon as `<C-w><` / `<C-w>>` resize it, or a drag
  is released, while `explorer.open` is saved only by `:set`: dragging a border
  states a preference, toggling the dock does not.
