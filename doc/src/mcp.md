# MCP server

tgv internals are fully exposed to agents through a MCP interface. Agents can perform complex data analysis throught an expressive SQL interface.

## Setup

```bash
codex mcp add tgv -- tgv mcp
claude mcp add tgv -- tgv mcp
agy mcp add tgv -- tgv mcp

# Or, ask your agents on how to install MCP servers
```

## Tools

{{#include ./generated/mcp/tools.md}}

## Example tool calls

{{#include ./generated/mcp/sql-example.md}}
