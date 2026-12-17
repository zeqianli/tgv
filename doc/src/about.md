# About tgv

TGV is a fast, native, and feature-rich suite to explore and analyze genomics data. TGV includes an app, a TUI (terminal user interface), and a MCP server. It aims to provide an modern and user-friendly genomics research experience. .

TODO: demo video / screenshot

# Installation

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
