# Commands

## Normal mode

Most normal mode commands support a count prefix, as in Vim (for example, `20h` moves left by 20 units).

{{#include ./generated/normal.md}}

## Command mode

Press `:` in normal mode to enter command mode.

<!--
{{#include ../generated/command-keys.md}}-->

{{#include ./generated/commands.md}}

## Search mode

Press `/` in normal mode to enter search mode. All coordinates are 1-based and inclusive.
<!--
{{#include ../generated/search-keys.md}}-->

{{#include ./generated/search.md}}

## Contig list mode

Run `:ls` to enter contig list mode.

{{#include ./generated/contigs.md}}

## Insert mode

Focus an [editable BED track](./formats.md#bed) and press `i` or `a`.
Use counts to repeat an edit (for example, `3x` removes three columns).
Combine `d` with a motion to erase a range: `d3l` removes three columns to the
right starting at the cursor, `de` removes through the end of a feature, and
`dw` removes up to the next feature. Changing track focus exits insert mode.

{{#include ./generated/insert.md}}
