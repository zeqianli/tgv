# Local MCP server

tgv runs as a local [MCP](https://modelcontextprotocol.io) server so agents can query genomic files and interact with your tgv session.

## Setup

Install tgv first, then configure your MCP client to start `tgv mcp` as a stdio server.

```sh
# Codex
codex mcp add tgv -- tgv mcp

# Claude
claude mcp add tgv -- tgv mcp

# Other harnesses: ask your agent how to install MCP servers
```

The client starts tgv and communicates through standard input and output. No port, URL, or separate background process is needed. `tgv serve` is an alias for `tgv mcp`. Place global options before the subcommand, for example `tgv --offline mcp`. Positional file arguments and `--resume` are rejected; load files with the `load_dataset` tool instead. Standard output is reserved for MCP messages. Diagnostics go to standard error and to a log file at `~/.tgv/<timestamp>.log`.

## Tools

{{#include ./generated/mcp/tools.md}}

- `navigate` and `view_state` require a running viewer.
- With one viewer open, the tools use it automatically. With several viewers open, such as `tgv` in a terminal and `tgv-gui` in a window, the agent chooses one from your question (or asks you when it cannot tell) and calls `attach`.
- `load_dataset` cannot replace a dataset that a viewer is showing. Add or remove files in the viewer instead.
- `inspect_interval` and the region tables in `query` cover at most 100,000 bases.
- Coordinates are 1-based, with inclusive interval endpoints.
