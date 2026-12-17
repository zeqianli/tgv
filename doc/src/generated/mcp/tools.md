| Tool | Parameters | Description |
|---|---|---|
| `attach` | `pid` (integer) | Send later calls to the tgv viewer with this PID, from list_viewers. When several viewers are open and the question does not specify which one, ask the user before attaching. |
| `describe_tables` | — | Describe the SQL tables available to the query tool: columns, types, keys, scopes, usage notes, and example queries. |
| `get_dataset` | — | Describe the loaded reference and tracks, or report that no dataset is loaded. |
| `inspect_interval` | `region` ({contig, end, start}), `tracks?` (integer[] \| null) | Inspect a 1-based inclusive genome interval and return track, gene, and coverage statistics. |
| `list_viewers` | — | List the open tgv viewers: each viewer's PID, kind (tui or gui), reference, files, displayed locus, start time, and which viewer this server uses. Use this tool to choose a viewer when several are open. |
| `load_dataset` | `files` (string[]), `reference` (string \| null) | Load or replace a dataset from files on this computer. Track IDs reset on replacement. A dataset displayed by a tgv viewer cannot be replaced. |
| `navigate` | `region` ({contig, end, start}) | Show a 1-based inclusive region in the user's tgv viewer, fitted to the screen. The viewer tells the user how to go back. Requires a running tgv viewer. |
| `query` | `sql` (string), `limit?` (integer \| null), `region?` ({contig, end, start} \| null) | Run a read-only Polars SQL query over the dataset's reads, CIGAR operations, mismatches, base modifications, coverage, reference, variants, BED intervals, and genes. Call describe_tables first. Region tables need a 1-based inclusive region of at most 100,000 bases. |
| `view_state` | — | Report the region and zoom shown in the user's tgv viewer. Requires a running tgv viewer. |
