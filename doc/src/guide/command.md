# Commands

## Normal mode

Start in normal mode to navigate the genome. Press the keys in a sequence one at
a time. For example, `ge` means press `g`, then `e`. For `Ctrl-w j`, hold `Ctrl`
while pressing `w`, release both keys, and press `j`.

Put a count before a motion to repeat it. For example, `20h` moves left 20
columns, and `3w` moves to the third following feature. See
[how motions depend on the focused track](../usage.md#normal-mode).

{{#include generated/normal.md}}

In the terminal, `Ctrl-c` requests a quit like `:q`, and `Ctrl-z` suspends tgv.
Run `fg` in the shell to resume it. The [graphical viewer](./gui.md) also
supports desktop shortcuts.

## Command mode

Press `:` in normal or insert mode, type a command, and press `Enter` to run it.
Press `Esc` to cancel and return to the mode you started in.

### Editing a command or search

These keys work in both command and search modes.

{{#include generated/line.md}}

### Available commands

For example, type `:open reads.bam` and press `Enter`. The shorter form `:e reads.bam`
opens the same file. Aliases take the same arguments as the full command.

Square brackets mark optional arguments. Replace placeholders such as `<path>` with
your own values. An ellipsis (`…`) means you can supply more than one value.

{{#include generated/commands.md}}

See [saving sessions](./session.md#starting-and-saving-sessions) for how session names
and paths work.

## Search mode

Press `/` in normal or insert mode, enter a query, and press `Enter`.
The [line editing keys](#editing-a-command-or-search) also work here.
Positions start at 1, and a range includes both endpoints. Commas in numbers
are optional.

{{#include generated/search.md}}

See [search data and transcript selection](../usage.md#search-mode) for HGVS requirements.

## Contig list mode

Run `:ls` to browse contigs. The list starts on the current contig. When you
leave the list, you return to the mode you were in before running the command.

{{#include generated/contigs.md}}

## Insert mode

Focus an [editable BED track](../usage.md#insert-mode) and press `i` or `a`.
Use counts to repeat an edit. For example, `3x` removes three columns.
Combine `d` with a motion to erase a range. `d3l` removes three columns to the
right starting at the cursor, `de` removes through the end of a feature, and
`dw` removes up to the next feature. Changing track focus ends insert mode.

{{#include generated/insert.md}}
