# Audit of the Rust edition, one function at a time

Asked by the owner on 2026-12-29: every function of the program tested and tested again as a user would, fixed, improved, and then a new round, until the owner says stop. Base: 1.2.0 (`dfdb561`). Nothing here is committed or published without the owner's word.

One file per area, `<area>.md`, with one line per function:

| Function | How it was tested | Result | What changed |
|---|---|---|---|

Result is one of: `ok` (seen working), `fixed` (was wrong, now proven), `improved`, `VM` (only the virtual machine can prove it; say the exact steps), `open` (known problem not solved; say why). "Read the code and it looks right" is not a test: write `read only`.

## Method, for each function

1. List every function of the page first: each button, field, switch, tab, shortcut, menu entry, drop, state (empty, loading, error, long text, no permission, offline), and what it does behind the screen. That list is the table.
2. Take one line. Use it as a person would: open the page, click, type, wrong input, twice in a row, cancel in the middle, go away and come back, close the program in the middle, then the same in English and in a small window (960x600).
3. Look at the picture with your own eyes: cut text, overlap, misaligned pieces, a state that does not explain itself, a word nobody uses, a button that seems to do nothing.
4. Read the code that runs behind it: errors swallowed, work on the window's thread, a lock held, a file written without being safe against a cut, no undo, a value invented.
5. Found something: write the test that fails, fix the cause (not the symptom), see it pass, do step 2 again.
6. Write the line in the table before going to the next function.

A better idea than what exists (fewer clicks, clearer picture, faster) is welcome when it is small and certain. A big one goes to the end of the file under "Ideas for the owner".
