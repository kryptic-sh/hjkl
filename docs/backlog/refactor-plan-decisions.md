# Decisions the refactor plan needs

2026-12-23

The three choices under "Decisions for the owner" in
[plan 03](../plan/03-refactor.md): `VimEditorExt`'s shape, one chord timeout or
two, and the ID newtypes.

Options: (a) split the trait or (b) move its bodies out; (a) one timeout key or
(b) two documented ones; newtypes for (a) both ids, (b) `BufferId` only or (c)
none.

Recommendation (not an answer): as the plan says, (b), (a), (a): keeping the
trait changes no caller, one key makes `:set timeoutlen` reach the app's chords,
and today a buffer id and a window id are plain integer aliases.
