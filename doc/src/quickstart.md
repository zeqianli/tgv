# Quick start


## Download a local cache

Although not required, downloading your commonly used refernce genomes (e.g human) is highly recommended. The local download drastically speeds up genome viewing and is required for some features (HGVS).

```bash
# Example: download the hg38 reference genome. This can take a few minutes.
# See available refernce genomes with `tgv list-reference`
tgv download hg38
```

## The tgv desktop app

{{#include ./generated/gui/overview.html}}

```
# Open the hg38 human reference genome
tgv-gui
```

**Key-binding is the superpower of tgv. ** If you'are familiar with Vim, you 'll feel right at home. 

You can use mouse and arrow keys for basic navigate. Commonly used key bindings:
  - `h/l`: left and right. `H/L` for faster movement
  - `j/k`: move up and down in the focused track. `J/K` for master movement
  - `w/b`: Beginning of the next / previous feature of the focused track:
    - Alignments / references: next (`w`) or previous (`b`) exon
    - Intervals (e.g. `bed`) or variants (`VCF`): next / previous variants ()
  - `z/o`: Zoom in / out
  - `u / Ctrl-r` | Undo / redo  the last navigateion 

The app starts in **normal mode** by default. `:` switches from normal mode to **command mode**:
  - `:q` Quit. 
  - `:ls`: list contigs (`j/k` or arrow keys to select 
  - `:open path.bam`: Load a new file into the session
  - `Esc` | Return to normal or insert mode, whichever you came from | |

`/` switches from normal mode to **search mode** to quickly navigate to genoe locations. Valid quries include:
  - Position on same contig (chromosom): `/1000` 
  - Position on the differen contig (chromosome) `/17:7572659` 
  - Gene name: `/KRAS` |
  - HGVS-style location: `KRAS:p.12`, `KRAS:c.35`
  - `Esc` return to normal mode

See [usage](./usage.md) on more nabvigation key bindings. 

## The tgv terminal app

{{#include ./generated/tui/overview.html}}

```
# Open the hg38 human reference genome
tgv


```

The TUI client share the same genome viewer engine with the `tgv` app. This comes in handy when the app is not available (e.g. remote ssh sessions). The TUI client cannot render continuous graphics becuase of terminal graphics constaints, including continous zoom, dense variant information at high zoom, etc.

The same key inding applies.

## Connect tgv to agents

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
