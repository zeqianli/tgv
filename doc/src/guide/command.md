# Commands

## Normal mode

See [normal mode key bindings](../usage.md#normal-mode).

## Command mode

Press `:` in normal or insert mode, type a command, and press `Enter` to run it.
Press `Esc` to cancel and return to the mode you started in.

For example, type `:open reads.bam` and press `Enter`. The shorter form `:e reads.bam`
opens the same file. Aliases take the same arguments as the full command.

Square brackets mark optional arguments. Replace placeholders such as `<path>` with
your own values. An ellipsis (`…`) means you can supply more than one value.

{{#include generated/commands.md}}

See [saving sessions](./session.md#starting-and-saving-sessions) for how session names
and paths work.

## Search mode

See [search mode](../usage.md#search-mode).

## Contig list mode

Run `:ls` to list contigs. Select one with `j`, `k`, or the arrow keys.
Use `{` or `}` to move up or down by 30 rows. Press `Enter` to jump to the
selected contig or `Esc` to cancel.

## Insert mode

See [insert mode key bindings](../usage.md#insert-mode).
