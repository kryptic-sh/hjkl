# The app's operators do not take `[`, `]`, `s`, `/` or `?`

2027-01-02

An operator started in the app is `hjkl-vim`'s `PendingState::AfterOp`, which
has no state for `[`, `]`, `/`, `?` or the sneak `s`, and `parse_motion` has no
motion for them, so the reducer cancels: `d[[`, `d]}`, `d/pat` and `dsab` do
nothing and the following keys run as commands. The engine's own
operator-pending FSM takes them (`handle_op_prefixes`). Read from the code, not
run.

To fix: give the reducer states for these, or hand the operator to the engine.
