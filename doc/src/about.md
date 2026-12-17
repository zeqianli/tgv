# About tgv

tgv is a fast, native, and feature-rich tool suite to explore and analyze genomics data. tgv includes a desktop app, a TUI (terminal user interface), and an MCP server. It aims to provide a modern and user-friendly genomics research experience.

![tgv desktop app](./generated/gui/overview.png)

## Installation

{{#include ./generated/install.md}}

Verify the installation:
```bash
tgv --version
```

## Build from source

```bash
git clone https://github.com/zeqianli/tgv.git
cd tgv

cargo install --path crates/tgv --locked
```
