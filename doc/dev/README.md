# Developer documentation

## Updating the command reference

Edit the `commands!` declaration in `crates/gv-viewer/src/command.rs`. The first
name is the primary spelling, followed by any aliases. The handler determines
which arguments the parser accepts and how the reference shows them.

Run `cargo xtask docs` from the workspace root and include
`doc/src/guide/generated/commands.md` in the same change. The generator checks
names and descriptions and parses each example without executing it.
CI runs `cargo xtask docs --check` to detect missing or stale output.

Edit the surrounding guide text in `doc/src/guide/command.md`. Run
`mdbook build doc` to preview the book in `doc/book/`.
