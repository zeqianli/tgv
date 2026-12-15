use clap::Parser;
use gv_viewer::command::{self, Command};
use std::{error::Error, fmt::Write, fs, io, path::Path};

#[derive(Parser)]
#[command(name = "cargo xtask")]
enum Task {
    #[command(about = "Generate the command mode reference")]
    Docs {
        #[arg(long, help = "Check the committed reference without writing files")]
        check: bool,
    },
}

fn command_table() -> Result<String, Box<dyn Error>> {
    let mut table = String::from("| Command | Description | Examples |\n|---|---|---|\n");
    let mut seen = Vec::new();
    for command in Command::ALL {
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

fn main() -> Result<(), Box<dyn Error>> {
    let Task::Docs { check } = Task::parse();
    let relative = "doc/src/guide/generated/commands.md";
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(relative);
    let table = command_table()?;
    match fs::read(&path) {
        Ok(bytes) if bytes == table.as_bytes() => {
            println!("{relative} is up to date");
            return Ok(());
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(format!("Cannot read {relative}: {error}").into());
        }
        _ => {}
    }
    if check {
        return Err(format!("{relative} is missing or outdated. Run `cargo xtask docs`.").into());
    }
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, table)?;
    println!("Updated {relative}");
    Ok(())
}
