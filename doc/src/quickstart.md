# Quick start


## Download a local cache

Although not required, downloading your commonly used refernce genomes (e.g human) is highly recommended. The local download drastically speeds up genome viewing and is required for some features (HGVS).

```bash
# Example: download the hg38 reference genome. This can take a few minutes.
# See available refernce genomes with `tgv list-reference`
tgv download hg38
```

## The tgv desktop app

```
# Browse the hg38 human genome. You can also drag-and-drop bioinformatics files after app starts.
tgv-gui

# Or, use the command line interface.
tgv-gui alignment.bam variants.vcf intervals.bed -g hg38
```

{{#include ./generated/gui/overview.html}}

Mouse and trackpad navigateion in tgv is intuitive. 

**tgv's superpower is the Vim-inspired key-binding system.** It comes with a small learning curve but it gives you a superpower in navigation. If you'are familiar with Vim, you 'll feel right at home. 

Commonly used key bindings:
- `h/l`: left and right. `H/L` for faster movement. Mouse, track pad and arrow keys for basic navigate
- `j/k`: move up and down in the focused track. `J/K` for master movement
- `w/b`: Beginning of the next / previous feature of the focused track:
  - Alignments / references: next (`w`) or previous (`b`) exon
  - Intervals (e.g. `bed`) or variants (`VCF`): next / previous variants ()
- `z/o`: Zoom in / out
- `u / Ctrl-r` | Undo / redo  the last navigateion 

Above are keybindings under **normal mode**, the default state of the app. Typing `:` switches from normal mode to **command mode**:
- `:q` Quit. 
- `:ls`: which contigs (`j/k` or arrow keys to select, `Esc` to return).
- `:open path.bam`: Load a new file into the session

`Esc` returns to normal mode. Typing `/` switches from normal mode to **search mode** to quickly navigate to genome locations. You can query by a rich query system:
- Position on same contig (chromosom): `/1000` 
- Position on the differen contig (chromosome) `/17:7572659` 
- Gene name: `/KRAS` |
- HGVS-style location: `KRAS:p.12`, `KRAS:c.35`

See [usage](./usage.md) on more navigation key bindings. 

## The tgv terminal app

{{#include ./generated/tui/overview.html}}

```
# Browse the hg38 human reference genome in the terminal
tgv

```

The TUI client is handy when the desktop app is not available (e.g. browsing files in the server through ssh sessions). TGV `TUI` shares the same genome browsing engine and keybinding system. 

The TUI client cannot render continuous graphics becuase of terminal graphics constaints, including continous zoom, dense variant information at high zoom, etc.

## Connect tgv to agents

TODO

{{#include ./generated/mcp/tools.md}}

{{#include ./generated/mcp/sql-example.md}}


## Supported formats

tgv supports major bioinformatics formats and reference genomes:
- Reference: `hg38` (default) / hg19, most UCSC accession IDs, fastqs (indexed), `2bit`
- Alignments: `BAM`, `CRAM`
- Variants: `VCF` (uncompressed or compressed, index supported), `bcf`
- Intervals: `bed` (uncompressed or compressed, index supported), `bigbed`
- Continous: `bigwig`, `bedgraph`, `wig`

tgv also support remote files:
- HTTP
- AWS, with SSO login supported
- TODO
