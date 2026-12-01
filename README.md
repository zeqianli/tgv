# tgv

[![Crates version](https://img.shields.io/crates/v/tgv)](https://crates.io/crates/tgv) [![Conda version](https://img.shields.io/conda/v/bioconda/tgv)](https://anaconda.org/bioconda/tgv)

TGV is a fast, native, and feature-rich genome browser suite pushing modern features. It aims to provide an efficient and user-friendly bioinformatics research experience. 

- Performance: TGV runs on a Rust core written from scratch with a performant data engine [performant data engine](https://pola.rs/posts/release-polars-2/).
- TUI client: TGV ships a genome viewer running entirely in the terminal. SSH sessions no longer feel like a black box.
- Modern software experience: Smooth user interface, vim-like key binding, object storage support
- First-class agent support: TGV internal is fully exposed to agents through MCP. A multi-omics analysis takes a few lines of SQL queries. 


https://github.com/user-attachments/assets/8b630f0e-6bcc-4aff-88f3-9e2465550f32


## [**Installation**](doc/src/installation.md)


> [!NOTE]
> tgv is in early development. Please report bugs and we will fix them asap.

- cargo: `cargo install tgv --locked`
- brew: `brew tap zeqianli/tgv && brew install tgv`
- bioconda: `conda install bioconda::tgv`
- Pre-built binaries: [GitHub Releases](https://github.com/zeqianli/tgv/releases/)

Install tgv MCP: 
- Codex: `codex mcp add tgv -- tgv mcp`
- Claude: `claude mcp add tgv -- tgv mcp`
- Others: ask your agent

## Quick start

```bash
# TUI: Browse the hg38 human genome (internet needed)
tgv

# GUI
tgv-gui
```

- `:q`: Quit
- `h/j/k/l`: Left / down / up / right. `H/J/K/L` for faster navigation
- `W/B/w/b`: Next gene / previous gene / next exon / previous exon
- `z/o`: Zoom in / out
- `/_gene_` / `/_chr_:_position_`: Go to a gene (e.g. `/TP53`) or a position (e.g. `/1:2345`)
- `_number_` + `_movement_`: Repeat movements (e.g. `20B`: back 20 genes)
- `:ls`: Switch chromosomes
- `:e _file_`: Open more files, or drag them into the terminal
- Mouse: click, scroll, drag and hover.

[Full bindings](doc/src/usage.md)


[Documentation](doc/src/SUMMARY.md)

[![Star History Chart](https://api.star-history.com/svg?repos=zeqianli/tgv&type=Date)](https://www.star-history.com/#zeqianli/tgv&Date)
