use gv_core::{
    Error as CoreError,
    formats::{
        EditSupport, FileFormat, FormatCategory, FormatSpec, IndexRequirement, RemoteSupport,
    },
    settings::classify_and_build_tracks,
};
use std::{collections::HashSet, error::Error, fmt::Write};

pub fn render() -> Result<String, Box<dyn Error>> {
    validate()?;

    let mut out = String::from("<div class=\"format-tables\">\n\n");
    let mut first = true;
    for &category in FormatCategory::ALL {
        let specs: Vec<FormatSpec> = FileFormat::ALL
            .iter()
            .map(|format| format.spec())
            .filter(|spec| spec.category == category)
            .collect();
        if specs.is_empty() {
            continue;
        }
        if !first {
            out.push('\n');
        }
        first = false;
        writeln!(
            out,
            "### {}\n\n| Extensions | Remote | Description |\n|---|---|---|",
            category.label()
        )?;
        for spec in specs {
            writeln!(
                out,
                "| {} | {} | {} |",
                format_extensions(spec.extensions),
                format_remote(spec.remote),
                format_description(spec).replace('|', "\\|"),
            )?;
        }
    }
    out.push_str("\n</div>\n");

    Ok(out)
}

fn validate() -> Result<(), Box<dyn Error>> {
    let mut seen_extensions = HashSet::new();
    for &format in FileFormat::ALL {
        let spec = format.spec();
        if spec.format != format {
            return Err(format!("Format spec mismatch for {format:?}").into());
        }
        if spec.name.trim().is_empty() {
            return Err(format!("Missing name for {format:?}").into());
        }
        if spec.extensions.is_empty() {
            return Err(format!("No extensions declared for {format:?}").into());
        }

        if let IndexRequirement::Required(exts) | IndexRequirement::Optional(exts) = spec.index {
            if exts.is_empty() {
                return Err(format!("Empty index extension list for {format:?}").into());
            }
            for &ext in exts {
                if !ext.starts_with('.') || ext.contains(char::is_whitespace) {
                    return Err(format!("Invalid index extension {ext:?} for {format:?}").into());
                }
            }
        }

        for &ext in spec.extensions {
            if !ext.starts_with('.')
                || ext.contains(char::is_whitespace)
                || ext != ext.to_ascii_lowercase()
            {
                return Err(format!("Invalid extension {ext:?} for {format:?}").into());
            }
            if !seen_extensions.insert(ext) {
                return Err(format!("Duplicate extension {ext:?}").into());
            }

            let sample = format!("sample{ext}");
            if FileFormat::from_path(&sample) != Some(format) {
                return Err(format!("Extension {ext:?} did not round-trip to {format:?}").into());
            }
            let upper = format!("SAMPLE{}", ext.to_ascii_uppercase());
            if FileFormat::from_path(&upper) != Some(format) {
                return Err(format!(
                    "Uppercase extension {upper:?} did not round-trip to {format:?}"
                )
                .into());
            }

            let local_result = classify_and_build_tracks(std::slice::from_ref(&sample));
            if spec.category == FormatCategory::Reference {
                if local_result.is_ok() {
                    return Err(format!(
                        "Reference format {format:?} ({ext}) was accepted as a positional track"
                    )
                    .into());
                }
            } else {
                let paths = local_result.map_err(|error| {
                    format!("Track format {format:?} ({ext}) failed classification: {error}")
                })?;
                if paths.len() != 1 {
                    return Err(format!(
                        "Expected 1 track path for {sample:?}, got {}",
                        paths.len()
                    )
                    .into());
                }

                let remote = format!("s3://bucket/{sample}");
                let remote_result = classify_and_build_tracks(std::slice::from_ref(&remote));
                match (spec.remote, remote_result) {
                    (RemoteSupport::S3, Ok(paths)) if paths.len() == 1 => {}
                    (RemoteSupport::S3, result) => {
                        return Err(format!(
                            "Expected S3 support for {format:?} ({ext}), got {result:?}"
                        )
                        .into());
                    }
                    (
                        RemoteSupport::LocalOnly,
                        Err(CoreError::UnsupportedRemoteFormat { format: name, .. }),
                    ) if name == spec.name => {}
                    (RemoteSupport::LocalOnly, result) => {
                        return Err(format!(
                            "Expected UnsupportedRemoteFormat({:?}) for {format:?} ({ext}), got {result:?}",
                            spec.name
                        )
                        .into());
                    }
                }
            }
        }
    }
    Ok(())
}

fn format_extensions(extensions: &[&str]) -> String {
    extensions
        .iter()
        .map(|ext| format!("`{ext}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn join_extensions_or(extensions: &[&str]) -> String {
    let items: Vec<String> = extensions.iter().map(|ext| format!("`{ext}`")).collect();
    match items.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} or {second}"),
        [rest @ .., last] => format!("{}, or {last}", rest.join(", ")),
    }
}

fn format_remote(remote: RemoteSupport) -> &'static str {
    match remote {
        RemoteSupport::LocalOnly => "",
        RemoteSupport::S3 => "S3",
    }
}

fn format_description(spec: FormatSpec) -> String {
    let mut parts = Vec::new();
    match spec.index {
        IndexRequirement::None | IndexRequirement::BuiltIn => {}
        IndexRequirement::Required(exts) => {
            parts.push(format!("Requires {} index.", join_extensions_or(exts)));
        }
        IndexRequirement::Optional(exts) => {
            parts.push(format!("Optional {} index.", join_extensions_or(exts)));
        }
    }
    match (spec.edit, spec.index) {
        (EditSupport::ReadOnly, _) => {}
        (EditSupport::WholeFile, IndexRequirement::None) => {
            parts.push(String::from("Editable."));
        }
        (EditSupport::WholeFile, _) => {
            parts.push(String::from("Editable when unindexed."));
        }
    }
    if !spec.description.is_empty() {
        parts.push(spec.description.replace('\n', "<br>"));
    }
    parts.join("<br>")
}
