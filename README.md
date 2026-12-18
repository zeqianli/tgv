# tgv

TGV is a fast, native, and feature-rich genome browser suite pushing modern features. It aims to provide an efficient and user-friendly bioinformatics research experience. 

<table>
  <tr>
    <td width="50%"><video src="https://github.com/user-attachments/assets/d1132b5d-7719-4e84-9f3f-a3d53c06293f" controls muted></video></td>
    <td width="50%"><video src="https://github.com/user-attachments/assets/8396afce-2fe9-4322-a41c-aaddece2f2db" controls muted></video></td>
  </tr>
</table>

## Installation

> [!NOTE]
> TGV is in early development. Please [report bugs](https://github.com/zeqianli/tgv/issues), and we will fix them as soon as possible.

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/zeqianli/tgv/releases/latest/download/tgv-installer.sh | sh
```

Verify the installation:
```bash
tgv --version
```

Connect tgv to agents through MCP:
```bash
codex mcp add tgv -- tgv mcp
claude mcp add tgv -- tgv mcp
agy mcp add tgv -- tgv mcp

# Or, ask your agents on how to install MCP servers
```

## Build from source

```bash
git clone https://github.com/zeqianli/tgv.git
cd tgv

cargo install --path crates/tgv --locked
```

## Quick start

```bash
# TUI: browse the hg38 human genome (internet needed)
tgv

# GUI
tgv-gui
```

See the documentation at [tgvproject.org](https://tgvproject.org).
