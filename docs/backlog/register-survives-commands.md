# A register outlives a command that does not use it

2027-01-02

After `"a`, a command that takes no register, completed or failed, leaves it
pending here and neovim clears it: `"amax`, `"afex`, `"agzx`. Only a cancelled
chord clears it now (`cancel_chord`). A `;` or `,` operator with no previous
find is one such failure. Read from the code, not run.
