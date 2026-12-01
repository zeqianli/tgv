# tgv

[![Crates version](https://img.shields.io/crates/v/tgv)](https://crates.io/crates/tgv) [![Conda version](https://img.shields.io/conda/v/bioconda/tgv)](https://anaconda.org/bioconda/tgv)


TGV is a fast, native, and feature-rich genome browser suite pushing modern features. It aims to provide an efficient and user-friendly bioinformatics research experience. 

<table>
  <tr>
    <td width="50%"><video src="https://github.com/user-attachments/assets/d1132b5d-7719-4e84-9f3f-a3d53c06293f" controls muted></video></td>
    <td width="50%"><video src="https://github.com/user-attachments/assets/8396afce-2fe9-4322-a41c-aaddece2f2db" controls muted></video></td>
  </tr>
</table>

- **TUI client**: TGV ships with a TUI genome viewer entirely in the terminal
- **Performance**: A Rust core written from scratch on top of the [Polars](https://pola.rs/posts/release-polars-2/) data engine.
- **Modern software experience**: Smooth user interface, Vim-style key binding, object storage support
- **First-class agent support**: TGV internal is fully exposed to agents through MCP. Agents uses a simple SQL dialect to perform complex multi-omics analysis.



## [Installation](doc/src/installation.md)

> [!NOTE]
> TGV is in early development. Please [report bugs](https://github.com/zeqianli/tgv/issues), and we will fix them as soon as possible.

- cargo: `cargo install tgv --locked && cargo install tgv-gui --locked`)
- brew: `brew tap zeqianli/tgv && brew install tgv`
- bioconda: `conda install bioconda::tgv`
- Pre-built binaries: [GitHub Releases](https://github.com/zeqianli/tgv/releases/)

Add the TGV MCP server to your agents:

- Claude Code: `claude mcp add tgv -- tgv mcp`
- Codex: `codex mcp add tgv -- tgv mcp`
- Others: ask your agent to add `tgv mcp` as a stdio MCP server

## Quick start

```bash
# TUI: browse the hg38 human genome (internet needed)
tgv

# GUI
tgv-gui
```

- `:q`: quit
- `h/j/k/l`: left, down, up, and right; `H/J/K/L` move faster
- `W/B/w/b`: next gene, previous gene, next exon, and previous exon
- `z/o`: zoom in and out
- `/TP53`, `/1:2345`, or `/KRAS:p.12`: go to a gene, a position, or an HGVS expression
- `<count><motion>`: repeat a motion, such as `20B` to go back 20 genes
- `:ls`: switch chromosomes
- `:e <file>`: open more files, or drag them into the terminal
- Mouse: click, scroll, drag, and hover

See the [full key bindings](doc/src/usage.md) and the [documentation](doc/src/SUMMARY.md).

[![Star history chart](https://api.star-history.com/svg?repos=zeqianli/tgv&type=Date)](https://www.star-history.com/#zeqianli/tgv&Date)
