# Split refusals report at Info, so RPC answers success

2026-12-30

`:split`, `:vsplit` and `:tabnew` report a refused open (a path outside the
working directory) at Info severity, so `Outcome` carries no error and
`nvim_command("split /outside")` returns success where vim raises an error. The
existing nvim-api test passes only because of the severity.

Fix: report the refusal at Error severity as part of C4/C5 of
[the command seam plan](../plan/command-seam.md), where the needs checks move
into the command table and severity becomes uniform.
