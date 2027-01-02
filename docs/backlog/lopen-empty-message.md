# `:lopen` on an empty location list prints an info, not E776

2026-12-30

Since `:lopen` routes to the `hjkl-ex` location-list handler, an empty location
list reports the info `location list is empty` (`app/quickfix/mod.rs`) where vim
raises `E776: No location list`. The app words the message itself, in
`handle_qf_command` and `qf_after_nav`, for the quickfix list too.

It would take an E776 there for the location list (check headless, embed and the
oracle, and what vim says for an empty quickfix list).
