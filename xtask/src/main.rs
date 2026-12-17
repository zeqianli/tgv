mod cli;
mod formats;
mod gui;
mod install;
mod mcp;
mod tour;
mod tui;

use clap::Parser;
use gv_viewer::{
    bindings::{Binding, BindingAction, Command, Contig, Insert, Normal, NormalAndInsert, Search},
    command,
    keys::{Key, KeyCode},
    search::SearchForm,
};
use std::{error::Error, fmt::Write, fs, io, path::Path};

#[derive(Parser)]
#[command(name = "cargo xtask")]
enum Task {
    #[command(about = "Generate the commands and keyboard reference")]
    Docs {
        #[arg(long, help = "Check the committed reference without writing files")]
        check: bool,
        #[arg(long, conflicts_with = "check")]
        capture: bool,
    },
}

fn command_table() -> Result<String, Box<dyn Error>> {
    let mut table = String::from("| Command | Description | Examples |\n|---|---|---|\n");
    let mut seen = Vec::new();
    for command in command::Command::ALL {
        let spec = command.spec();
        if spec.description.trim().is_empty() {
            return Err(format!("Missing description for :{}", spec.name).into());
        }
        for name in spec.names() {
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Err(format!("Invalid name {name:?} for {command:?}").into());
            }
            for &(previous, ignore_case) in &seen {
                if name == previous
                    || ((ignore_case || spec.ignore_case) && name.eq_ignore_ascii_case(previous))
                {
                    return Err(format!("Conflicting command names :{previous} and :{name}").into());
                }
            }
            seen.push((name, spec.ignore_case));
        }
        for example in spec.examples {
            let Some(input) = example.strip_prefix(':') else {
                return Err(format!("Expected ':' in example {example:?}").into());
            };
            if !spec.matches(input.split_whitespace().next().unwrap_or_default()) {
                return Err(format!("Example {example:?} does not invoke :{}", spec.name).into());
            }
            command::parse(input)
                .map_err(|error| format!("Invalid example {example:?}: {error}"))?;
        }

        let mut syntax = format!("`{}`", spec.syntax());
        for alias in spec.aliases {
            write!(syntax, ", `:{alias}`")?;
        }
        let examples = spec
            .examples
            .iter()
            .map(|example| format!("`{example}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let case = if spec.ignore_case {
            " Case-insensitive."
        } else {
            ""
        };
        writeln!(
            table,
            "| {} | {}{case} | {} |",
            syntax.replace('|', "\\|"),
            spec.description.replace('|', "\\|"),
            examples.replace('|', "\\|")
        )?;
    }
    Ok(table)
}

fn shortcut(keys: &[Key]) -> String {
    let mut text = String::new();
    for key in keys {
        if key.modifiers.control {
            text.push_str("Ctrl-");
        }
        if key.modifiers.shift {
            text.push_str("Shift-");
        }
        match key.code {
            KeyCode::Char(' ') => text.push_str("Space"),
            code => text.push_str(&code.to_string()),
        }
        if key.modifiers.control && keys.len() > 1 {
            text.push(' ');
        }
    }
    text
}

fn key_table<T: BindingAction>(
    bindings: &[Binding<T>],
    normal_and_insert: &[Binding<NormalAndInsert>],
) -> Result<String, Box<dyn Error>> {
    let mut table = String::from("| Keys | Action |\n|---|---|\n");
    let mut seen: Vec<&[Key]> = Vec::new();
    let rows = bindings
        .iter()
        .map(|b| (b.keys, b.action.description()))
        .chain(
            normal_and_insert
                .iter()
                .map(|b| (b.keys, b.action.description())),
        );
    for (keys, description) in rows {
        let mut labels = Vec::new();
        for &sequence in keys {
            let label = shortcut(sequence);
            if description.trim().is_empty() {
                return Err(format!("Missing description for {label}").into());
            }
            for previous in &seen {
                if sequence.starts_with(previous) || previous.starts_with(sequence) {
                    return Err(format!(
                        "Conflicting shortcuts {} and {label}",
                        shortcut(previous)
                    )
                    .into());
                }
            }
            seen.push(sequence);
            labels.push(format!("`{label}`"));
        }
        writeln!(
            table,
            "| {} | {} |",
            labels.join(", ").replace('|', "\\|"),
            description.replace('|', "\\|")
        )?;
    }
    Ok(table)
}

fn search_table() -> Result<String, Box<dyn Error>> {
    let mut table = String::from("| Search | Action | Examples |\n|---|---|---|\n");
    for spec in SearchForm::ALL {
        let mut examples = Vec::new();
        for example in spec.examples {
            let (form, _) = SearchForm::parse(example)?;
            if form != spec.form {
                return Err(format!(
                    "Example /{example} parsed as {form:?}, expected {:?}",
                    spec.form
                )
                .into());
            }
            examples.push(format!("`/{example}`"));
        }
        writeln!(
            table,
            "| `/{}` | {} | {} |",
            spec.syntax,
            spec.description,
            examples.join("<br>")
        )?;
    }
    Ok(table)
}

fn main() -> Result<(), Box<dyn Error>> {
    let Task::Docs { check, capture } = Task::parse();
    let directory = "doc/src/generated";
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let root = workspace_root.join(directory);
    if capture {
        gui::capture(&root.join("gui"))?;
        tui::capture(&root.join("tui"))?;
        mcp::capture_sql_example(&root.join("mcp"))?;
    }
    let cli_docs = cli::render()?;
    let tables = [
        ("gui/overview.html", gui::render(&root.join("gui"))?),
        ("tui/overview.html", tui::render(&root.join("tui"))?),
        ("mcp/tools.md", mcp::render_tools()?),
        ("mcp/sql-example.md", mcp::render_sql_example(&root.join("mcp"))?),
        ("commands.md", command_table()?),
        ("normal.md", key_table(Normal::ALL, NormalAndInsert::ALL)?),
        ("insert.md", key_table(Insert::ALL, NormalAndInsert::ALL)?),
        ("contigs.md", key_table(Contig::ALL, &[])?),
        ("command-keys.md", key_table(Command::ALL, &[])?),
        ("search-keys.md", key_table(Search::ALL, &[])?),
        ("search.md", search_table()?),
        ("cli-options.md", cli_docs.options),
        ("cli-subcommands.md", cli_docs.subcommands),
        ("formats.md", formats::render()?),
        ("install.md", install::render(&workspace_root)?),
    ];
    let mut stale = Vec::new();
    for (name, table) in tables {
        let path = root.join(name);
        let relative = format!("{directory}/{name}");
        match fs::read(&path) {
            Ok(bytes) if bytes == table.as_bytes() => continue,
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(format!("Cannot read {relative}: {error}").into());
            }
            _ => {}
        }
        if check {
            stale.push(relative);
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, table)?;
            println!("Updated {relative}");
        }
    }
    if !stale.is_empty() {
        return Err(format!(
            "Missing or outdated files: {}. Run `cargo xtask docs`.",
            stale.join(", ")
        )
        .into());
    }
    if check {
        println!("Command and keyboard references are up to date");
    }
    Ok(())
}
