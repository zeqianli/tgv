# Quick start

## Download a local cache

A local cache is optional, but we recommend downloading the reference genomes you use often (for example, human). A local cache speeds up genome viewing and is required for features such as HGVS.

```bash
# Example: download the hg38 reference genome. This can take a few minutes.
# See available reference genomes with `tgv list`.
tgv download hg38
```

## The tgv desktop app

```bash
# Browse the hg38 human genome. You can also drag and drop bioinformatics files after the app starts.
tgv-gui

# Or use the command-line interface.
tgv-gui alignment.bam variants.vcf intervals.bed -g hg38
```

{{#include ./generated/gui/overview.html}}

Mouse and trackpad navigation in tgv is intuitive.

**tgv's superpower is its Vim-inspired key-binding system.** It has a small learning curve, but it gives you fast and powerful navigation. If you are familiar with Vim, you will feel right at home.

Common key bindings:
- `h`/`l`: Move left or right. Use `H`/`L` for faster movement. You can also use a mouse, trackpad, or arrow keys for basic navigation.
- `j`/`k`: Move up or down in the focused track. Use `J`/`K` for faster movement.
- `w`/`b`: Move to the start of the next (`w`) or previous (`b`) feature in the focused track:
  - Alignments and references: next (`w`) or previous (`b`) exon.
  - Intervals (for example, BED) or variants (VCF): next (`w`) or previous (`b`) feature or variant.
- `z`/`o`: Zoom in or out.
- `u` / `Ctrl-r`: Undo or redo the last navigation step.

These key bindings work in **normal mode**, the default state of the app. Press `:` to switch from normal mode to **command mode**:
- `:q`: Quit.
- `:ls`: Switch contigs (use `j`/`k` or the arrow keys to select, and press `Esc` to return).
- `:open path.bam`: Load a new file into the session.

Press `Esc` to return to normal mode. Press `/` in normal mode to enter **search mode** and move quickly to genome locations. Search mode supports these queries:
- Position on the same contig (chromosome): `/1000`
- Position on a different contig (chromosome): `/17:7572659`
- Gene name: `/KRAS`
- HGVS-style location: `/KRAS:p.12`, `/KRAS:c.35`

See [Commands](./command.md) for more navigation key bindings.

## The tgv terminal app

{{#include ./generated/tui/overview.html}}

```bash
# Browse the hg38 human reference genome in the terminal.
tgv
```

The TUI client is useful when the desktop app is not available, such as when you browse files on a server over SSH. The tgv TUI uses the same genome browsing engine and key-binding system.

Because of terminal graphics limits, the TUI client cannot render continuous graphics such as smooth zoom or dense variant views at high zoom.

## Connect tgv to agents

Agents can connect to tgv through MCP (Model Context Protocol): 

```bash
codex mcp add tgv -- tgv mcp
claude mcp add tgv -- tgv mcp
agy mcp add tgv -- tgv mcp

# Or, ask your agents on how to install MCP servers
```

Agents can control datasets in the tgv session, navigate genomes, or perform complex analysis through SQL queries powered by the performant data engine in tgv. See [MCP server](./mcp.md) the full list of tools (or ask your agents).

## Supported formats

tgv supports major bioinformatics formats and reference genomes, in both local and remote storage. See [Supported formats](./formats.md) for details.
