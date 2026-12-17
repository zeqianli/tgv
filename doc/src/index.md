# tgv

TGV is a fast, native, and feature-rich genome browser suite pushing modern features. It aims to provide an efficient and user-friendly bioinformatics research experience.


TUI client: TGV ships with a TUI genome viewer entirely in the terminal
Performance: A Rust core written from scratch on top of the Polars data engine.
Modern software experience: Smooth user interface, Vim-style key binding, object storage support
First-class agent support: TGV internal is fully exposed to agents through MCP. Agents uses a simple SQL dialect to perform complex multi-omics analysis.

- It reads BAM, CRAM, VCF, BCF, BED, and bigBed files.
- It uses UCSC reference genomes and annotations, or a custom FASTA or 2bit reference.
- It can save and restore the open files and position in a [session file](./guide/session.md).
- It runs as a [local MCP server](./guide/server.md), so agents can query the loaded files and move the viewer.

Start with [Installation](./getting_started/installation.md), then see [Usage](./usage.md) for key bindings and command-line options.

# Installation

tgv ships with a TUI program, a GUI program, and a MCP server. Choose whichever fits your workflow, they share the same engine.

Recommmended
```
# TODO: install command
```

Verify the install
```
tgv -v

# Add tgv as a MCP
TODO
```

## Download a local cache

Although not required, downloading of local cache of your commonly used refernce genomes is highly recommended - this drastically speeds up genome viewing and is required or some features (HGVS).

```bash
# Example: download a hg38 local cache. 
# See available genomes with `tgv list-reference`
tgv download hg38
```


## Build from source

```bash
git clone https://github.com/zeqianli/tgv.git
cd tgv

cargo install --path crates/tgv --locked
```
