# Developer documentation

[Building the interactive GUI overview](gui-overview.md)

## Updating the command reference

Edit the `commands!` declaration in `crates/gv-viewer/src/command.rs`. The first
name is the primary spelling, followed by any aliases. The handler determines
which arguments the parser accepts and how the reference shows them.

Define keyboard shortcuts in the `bindings!` declarations in
`crates/gv-viewer/src/bindings.rs`. Each bracketed sequence is an alternative
for the same action. `NormalAndInsert` bindings apply to both normal and insert modes.

For an action with a numeric parameter, group the shortcuts under one
declaration such as `FarLeft(columns: u64 = 30)`. Each row supplies the value and
its key sequences. The interpreter receives the value in `NormalAndInsert::FarLeft(columns)`,
and the description uses the same `columns` value. Keep step sizes in these
rows so changing a shortcut updates both behavior and documentation.

Add search forms to `search_forms!` in the `search` module and return the
matching form from the parser.

Run `cargo xtask docs` from the workspace root and include the updated files
under `doc/src/generated/` in the same change. The generator checks
for conflicting names and key sequences and parses command and search examples
without executing them.
CI runs `cargo xtask docs --check` to detect missing or stale output.

Edit the surrounding guide text in `doc/src/guide/command.md`. Run
`mdbook build doc` to preview the book in `doc/book/`.
