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
