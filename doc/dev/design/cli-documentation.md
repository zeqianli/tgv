# Generating the CLI reference from clap

**Status** — Proposed

The [command-line options section](../../src/usage.md#command-line-options)
duplicates part of the CLI definition. For example, `tgv download` accepts
`--source`, but the page omits it. Generate the reference from the same clap
derive declarations that parse `tgv` invocations. Keep the existing workflow
for [updating the command reference](../README.md#updating-the-command-reference).

## Source of truth

[`Cli`](../../../crates/tgv/src/settings.rs) already combines the flattened
[`ViewerArgs`](../../../crates/gv-viewer/src/settings.rs) with the optional
`Commands` subcommand enum. Clap's derive macros expose that whole tree
through `CommandFactory`. This gives the generator access to the public
spellings, help text, and value metadata without a second registry.

```mermaid
flowchart LR
    V[ViewerArgs] --> C[Cli]
    S[Commands] --> C
    C --> P[Runtime argument parsing]
    C --> F[CommandFactory]
    F --> X[cargo xtask docs]
    X --> M[Committed Markdown fragments]
    M --> U[mdBook usage page]
```

Add the `tgv` library to the [workspace dependencies](../../../Cargo.toml)
and inherit it in [xtask](../../../xtask/Cargo.toml) with the GUI feature
disabled. Put the renderer in `xtask/src/cli.rs`. Its input is the built
command tree for the terminal application.

```rust
use clap::CommandFactory;

let mut cli = tgv::settings::Cli::command();
cli.build();
```

Building the tree resolves clap's derived metadata before traversal. The
generator can inspect it without launching the viewer, loading settings, or
parsing terminal-formatted help. The GUI shares viewer arguments but has its
own entry point and is outside this proposal.

## What the generator owns

Register two outputs with the [existing generator](../../../xtask/src/main.rs).
Both live under `doc/src/guide/generated/`.

| Fragment | Contents |
|---|---|
| `cli-options.md` | Root positional arguments and options, including the flattened viewer arguments |
| `cli-subcommands.md` | One section per subcommand with its invocation, aliases, description, and local arguments |

Walk `get_arguments()` and `get_subcommands()` in clap's iteration order.
Recurse into each subcommand with its full invocation path. Use the same
argument renderer at every level so that, for example, the two
`--cache-dir` definitions retain their own metadata.

- Show short and long spellings together. Use the argument action, value
  names, arity, and requiredness to distinguish flags, values, and repeated
  positionals. Preserve explicit placeholders such as `MAPQ`.
- Show visible possible values and declared defaults. Omit implicit flag
  defaults such as `false`. Respect clap's settings for hiding values and
  defaults.
- Skip hidden arguments and subcommands, clap's automatic help and version
  flags, and its generated help subcommand. For public subcommands, use
  `get_all_aliases()` to retain `tgv serve`. It is already documented even
  though clap omits it from the normal help listing.
- Prefer long help and long about text, falling back to their short forms.
  Report missing descriptions with the full command path and argument name.
  Escape table separators and handle embedded line breaks before emitting
  Markdown. Output must be independent of terminal width and color settings.

## What stays in the usage page

Replace the hand-maintained table and subcommand list in
[`usage.md`](../../src/usage.md) with these includes under the existing heading.

```markdown
{{#include guide/generated/cli-options.md}}

{{#include guide/generated/cli-subcommands.md}}
```

Before replacing the table, compare its descriptions with the existing clap
help. Preserve guidance unique to the page, including session and server
links, examples, and application behavior, in the surrounding prose. Resolve
conflicting descriptions with the author. For example, the page and the CLI
help describe different input requirements for `--no-reference`.

The sync check covers facts exposed by clap. The application resolves the
`hg38` fallback for `--reference` after parsing. Moving that default into
clap for display would change what the application sees when the user omits
the option. Keep runtime defaults and post-parse validation in their current
locations. Their documentation still needs human review.

## Regeneration and verification

Extend the existing write and check paths so both modes render identical
bytes. Commit the fragments alongside CLI changes so the website can build
from the checkout with mdBook alone. The [CI workflow](../../../.github/workflows/test.yml)
already runs the check.

Verify the implementation from the workspace root.

1. Run `cargo xtask docs` twice. The second run should leave the files unchanged.
2. Inspect the output for the root file arguments, `--min-mapq`, the
   `tgv serve` alias, `tgv download --source`, and `tgv list --all`.
3. Run `cargo xtask docs --check` on clean output. Then make one fragment
   stale and remove the other. The check should fail, identify both paths,
   and leave the working tree untouched.
4. Regenerate, rerun the check, and run `mdbook build doc`. Inspect the
   rendered usage page for broken tables, headings, and links.

## Future example checks

If CLI examples become generated content, store each invocation as an
argument vector including the program name. Render and validate the same
vector with `Cli::try_parse_from` before writing the fragments. This checks
syntax without running commands or accessing datasets. Keep independent
behavior tests for application-level constraints.
