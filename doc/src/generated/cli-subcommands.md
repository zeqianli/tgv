### Subcommands

#### `tgv mcp`

Alias: `tgv serve`

Serve datasets to agents through MCP over standard input and output

#### `tgv download`

Download reference data

| Argument | Description |
|---|---|
| `<REFERENCE>` | Reference genome to download |
| `--cache-dir <CACHE_DIR>` | Cache directory<br>Default: `~/.tgv` |
| `--source <SOURCE>` | Select the UCSC download source<br>Possible values:<br>`auto`: Try UCSC MariaDB first, then fall back to HTTPS<br>`db`: Only download from UCSC MariaDB<br>`https`: Only download from UCSC HTTPS table dumps<br>Default: `auto` |
| `--no-hgvs` | Skip the HGVS reference data (about 6 GB) |

#### `tgv list`

List reference genomes

| Argument | Description |
|---|---|
| `--all` | List all UCSC assemblies instead of the common genome names |
