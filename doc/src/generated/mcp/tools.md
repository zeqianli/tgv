| Tool | Parameters | Description |
|---|---|---|
| `attach` | `pid` (integer) | Send later calls to the TGV viewer with this pid, from list_viewers. When several viewers are open and the question doesn't say which one, ask the user before attaching. |
| `describe_tables` | — | Describe the SQL tables available to the query tool: columns, types, keys, scopes, usage notes, and example queries. |
| `get_dataset` | — | Describe the loaded reference and tracks, or report that no dataset is loaded. |
| `inspect_interval` | `region` ({contig, end, start}), `tracks?` (integer[] \| null) | Inspect a 1-based inclusive genome interval and return track, gene, and coverage statistics. |
| `list_viewers` | — | List the open TGV viewers: each one's pid, kind (tui or gui), reference, files, displayed locus, and start time, and which one this server uses. Use it to choose a viewer when several are open. |
| `load_dataset` | `files` (string[]), `reference` (string \| null) | Load or replace a dataset from files on this computer. Track IDs reset on replacement. A dataset that a TGV viewer displays can't be replaced. |
| `navigate` | `region` ({contig, end, start}) | Show a 1-based inclusive region in the user's TGV viewer, fitted to the screen. The viewer tells the user how to go back. Needs a running TGV viewer. |
| `query` | `sql` (string), `limit?` (integer \| null), `region?` ({contig, end, start} \| null) | Run a read-only Polars SQL query over the dataset's reads, CIGAR operations, mismatches, base modifications, coverage, reference, variants, BED intervals, and genes. Call describe_tables first. Region tables need a 1-based inclusive region of at most 100,000 bases. |
| `view_state` | — | Report the region and zoom that the user's TGV viewer shows. Needs a running TGV viewer. |
