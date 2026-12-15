use clap::{Arg, ArgAction, Command, CommandFactory, builder::PossibleValue, builder::StyledStr};
use std::{error::Error, fmt::Write};

pub struct CliDocs {
    pub options: String,
    pub subcommands: String,
}

pub fn render() -> Result<CliDocs, Box<dyn Error>> {
    let mut command = tgv::settings::Cli::command();
    command.build();
    let root_path = command.get_name().to_string();
    let options = render_arguments(&command, &root_path)?;
    let subcommands = render_subcommands(&command, &root_path)?;
    Ok(CliDocs {
        options,
        subcommands,
    })
}

fn is_documented_arg(arg: &Arg) -> bool {
    !arg.is_hide_set()
        && !matches!(
            arg.get_action(),
            ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong | ArgAction::Version
        )
}

fn is_documented_subcommand(subcommand: &Command) -> bool {
    !subcommand.is_hide_set() && subcommand.get_name() != "help"
}

fn first_non_empty(primary: Option<&StyledStr>, fallback: Option<&StyledStr>) -> Option<String> {
    primary
        .into_iter()
        .chain(fallback)
        .map(ToString::to_string)
        .find(|text| !text.trim().is_empty())
}

fn arg_label(arg: &Arg) -> String {
    if let Some(long) = arg.get_long() {
        format!("--{long}")
    } else if let Some(short) = arg.get_short() {
        format!("-{short}")
    } else {
        arg.get_id().to_string()
    }
}

fn inline_code(text: &str) -> String {
    let mut max_run = 0usize;
    let mut current_run = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            current_run += 1;
            max_run = max_run.max(current_run);
        } else {
            current_run = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    if text.starts_with('`') || text.ends_with('`') {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

fn format_table_text(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    let mut out = String::new();
    let mut pending_breaks = 0usize;
    for line in normalized.trim().lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !out.is_empty() {
                pending_breaks = 2;
            }
            continue;
        }
        if !out.is_empty() {
            let breaks = pending_breaks.max(1);
            for _ in 0..breaks {
                out.push_str("<br>");
            }
        }
        out.push_str(trimmed);
        pending_breaks = 0;
    }
    out
}

fn format_value_placeholder(arg: &Arg) -> String {
    let value_names: Vec<&str> = match arg.get_value_names() {
        Some(names) if !names.is_empty() => names.iter().map(|name| name.as_str()).collect(),
        _ => vec![arg.get_id().as_str()],
    };
    let num_args = arg.get_num_args();
    let min_values = num_args.map_or(1, |range| range.min_values());
    let max_values = num_args.map_or(1, |range| range.max_values());
    let is_multiple =
        matches!(arg.get_action(), ArgAction::Append) || max_values > value_names.len();
    let optional = if arg.is_positional() {
        !arg.is_required_set() || min_values == 0
    } else {
        min_values == 0
    };
    let (open, close) = if optional { ('[', ']') } else { ('<', '>') };
    let mut rendered = value_names
        .iter()
        .map(|name| format!("{open}{name}{close}"))
        .collect::<Vec<_>>()
        .join(" ");
    if is_multiple {
        rendered.push_str("...");
    }
    rendered
}

fn render_arg_syntax(arg: &Arg) -> String {
    if arg.is_positional() {
        return inline_code(&format_value_placeholder(arg));
    }

    let mut spellings = Vec::new();
    if let Some(short) = arg.get_short() {
        spellings.push(format!("-{short}"));
    }
    if let Some(aliases) = arg.get_visible_short_aliases() {
        for alias in aliases {
            spellings.push(format!("-{alias}"));
        }
    }
    if let Some(long) = arg.get_long() {
        spellings.push(format!("--{long}"));
    }
    if let Some(aliases) = arg.get_visible_aliases() {
        for alias in aliases {
            spellings.push(format!("--{alias}"));
        }
    }

    if arg.get_action().takes_values() {
        let placeholder = format_value_placeholder(arg);
        if let Some(last) = spellings.last_mut() {
            last.push(' ');
            last.push_str(&placeholder);
        }
    } else if matches!(arg.get_action(), ArgAction::Count)
        && let Some(last) = spellings.last_mut()
    {
        last.push_str("...");
    }

    spellings
        .iter()
        .map(|spelling| inline_code(spelling))
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_arguments(command: &Command, command_path: &str) -> Result<String, Box<dyn Error>> {
    let args: Vec<&Arg> = command
        .get_arguments()
        .filter(|arg| is_documented_arg(arg))
        .collect();
    if args.is_empty() {
        return Ok(String::new());
    }

    let mut table = String::from("| Argument | Description |\n|---|---|\n");
    for arg in args {
        let Some(description) = first_non_empty(arg.get_long_help(), arg.get_help()) else {
            return Err(format!(
                "Missing description for `{command_path}` argument `{}`",
                arg_label(arg)
            )
            .into());
        };

        let syntax = render_arg_syntax(arg);
        let mut cell = format_table_text(&description);

        if !arg.is_positional() && arg.is_required_set() {
            cell.push_str("<br>Required");
        }

        if arg.get_action().takes_values() && !arg.is_hide_possible_values_set() {
            let possible_values: Vec<PossibleValue> = arg
                .get_possible_values()
                .into_iter()
                .filter(|value| !value.is_hide_set())
                .collect();
            if !possible_values.is_empty() {
                let any_help = possible_values.iter().any(|value| {
                    value
                        .get_help()
                        .is_some_and(|help| !help.to_string().trim().is_empty())
                });
                if any_help {
                    cell.push_str("<br>Possible values:");
                    for value in &possible_values {
                        let name = inline_code(value.get_name());
                        if let Some(help) = value
                            .get_help()
                            .map(ToString::to_string)
                            .filter(|help| !help.trim().is_empty())
                        {
                            write!(cell, "<br>{name}: {}", format_table_text(&help))?;
                        } else {
                            write!(cell, "<br>{name}")?;
                        }
                    }
                } else {
                    let values = possible_values
                        .iter()
                        .map(|value| inline_code(value.get_name()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(cell, "<br>Possible values: {values}")?;
                }
            }
        }

        if arg.get_action().takes_values() && !arg.is_hide_default_value_set() {
            let defaults = arg.get_default_values();
            if !defaults.is_empty() {
                let values = defaults
                    .iter()
                    .map(|value| inline_code(&value.to_string_lossy()))
                    .collect::<Vec<_>>()
                    .join(", ");
                let label = if defaults.len() == 1 {
                    "Default"
                } else {
                    "Defaults"
                };
                write!(cell, "<br>{label}: {values}")?;
            }
        }

        writeln!(
            table,
            "| {} | {} |",
            syntax.replace('|', "\\|"),
            cell.replace('|', "\\|")
        )?;
    }

    Ok(table)
}

fn render_subcommands(command: &Command, parent_path: &str) -> Result<String, Box<dyn Error>> {
    let subcommands: Vec<&Command> = command
        .get_subcommands()
        .filter(|subcommand| is_documented_subcommand(subcommand))
        .collect();
    if subcommands.is_empty() {
        return Ok(String::new());
    }

    let mut out = String::from("### Subcommands\n");
    for subcommand in subcommands {
        render_subcommand_section(&mut out, subcommand, parent_path, 4)?;
    }
    Ok(out)
}

fn render_subcommand_section(
    out: &mut String,
    subcommand: &Command,
    parent_path: &str,
    heading_level: usize,
) -> Result<(), Box<dyn Error>> {
    let path = format!("{parent_path} {}", subcommand.get_name());
    let Some(description) = first_non_empty(subcommand.get_long_about(), subcommand.get_about())
    else {
        return Err(format!("Missing description for `{path}`").into());
    };

    let hashes = "#".repeat(heading_level.min(6));
    writeln!(out, "\n{hashes} {}\n", inline_code(&path))?;

    let aliases: Vec<String> = subcommand
        .get_all_aliases()
        .map(|alias| inline_code(&format!("{parent_path} {alias}")))
        .collect();
    if !aliases.is_empty() {
        let label = if aliases.len() == 1 {
            "Alias"
        } else {
            "Aliases"
        };
        writeln!(out, "{label}: {}\n", aliases.join(", "))?;
    }

    let normalized = description.replace("\r\n", "\n");
    writeln!(out, "{}", normalized.trim())?;

    let table = render_arguments(subcommand, &path)?;
    if !table.is_empty() {
        write!(out, "\n{table}")?;
    }

    for nested in subcommand
        .get_subcommands()
        .filter(|nested| is_documented_subcommand(nested))
    {
        render_subcommand_section(out, nested, &path, heading_level + 1)?;
    }

    Ok(())
}
