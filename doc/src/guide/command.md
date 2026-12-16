# Commands

## Normal mode

Most normal mode command supports a count prefix, similar to Vim (for example: `20h` moves left by 20 units.

[how motions depend on the focused track](../usage.md#normal-mode).

{{#include ../generated/normal.md}}

## Command mode

Enter command mode from normal mode by typing `:`. 

<!--
{{#include ../generated/command-keys.md}}-->

{{#include ../generated/commands.md}}

See [saving sessions](./session.md#starting-and-saving-sessions) for how session names and paths work.

## Search mode

Enter search mode from normal mode by typing `/`. All coordinates are 1-based and closed range. 
<!--
{{#include ../generated/search-keys.md}}-->


{{#include ../generated/search.md}}

See [search data and transcript selection](../usage.md#search-mode) for HGVS requirements.

## Contig list mode

Enter contig list mode from the `:ls` command.

{{#include ../generated/contigs.md}}

## Insert mode

Focus an [editable BED track](../usage.md#insert-mode) and press `i` or `a`.
Use counts to repeat an edit. For example, `3x` removes three columns.
Combine `d` with a motion to erase a range. `d3l` removes three columns to the
right starting at the cursor, `de` removes through the end of a feature, and
`dw` removes up to the next feature. Changing track focus ends insert mode.

{{#include ../generated/insert.md}}
