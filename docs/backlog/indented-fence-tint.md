# Code-block background: edges of the full-row fill

2026-08-02

In a list item, the opening fence's span starts at the backticks, so the indent
stays untinted while the block's other rows are tinted edge to edge. A proper
fix needs the block's start column from the grammar.

Also open: the fill's two consequences in [rendering](../rendering.md), and
whether `hjkl-markdown-tui` and `qf_dock_spans`, which build their own spans,
want the same fill (not checked).
