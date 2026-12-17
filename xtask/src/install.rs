use serde::Deserialize;
use std::{error::Error, fs, path::Path};

#[derive(Deserialize)]
struct DistWorkspace {
    dist: DistConfig,
}

#[derive(Deserialize)]
struct DistConfig {
    installers: Vec<String>,
}

#[derive(Deserialize)]
struct PackageManifest {
    package: PackageConfig,
}

#[derive(Deserialize)]
struct PackageConfig {
    name: String,
    repository: String,
}

pub fn render(workspace_root: &Path) -> Result<String, Box<dyn Error>> {
    let dist_path = workspace_root.join("dist-workspace.toml");
    let dist_raw = fs::read_to_string(&dist_path)
        .map_err(|error| format!("Cannot read {}: {error}", dist_path.display()))?;
    let dist_workspace: DistWorkspace = toml::from_str(&dist_raw)
        .map_err(|error| format!("Invalid {}: {error}", dist_path.display()))?;
    if !dist_workspace
        .dist
        .installers
        .iter()
        .any(|installer| installer == "shell")
    {
        return Err("dist-workspace.toml does not enable the \"shell\" installer".into());
    }

    let manifest_path = workspace_root.join("crates/tgv/Cargo.toml");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("Cannot read {}: {error}", manifest_path.display()))?;
    let manifest: PackageManifest = toml::from_str(&manifest_raw)
        .map_err(|error| format!("Invalid {}: {error}", manifest_path.display()))?;

    let name = manifest.package.name.trim();
    if name.is_empty() {
        return Err("Missing package.name in crates/tgv/Cargo.toml".into());
    }

    let repository = manifest
        .package
        .repository
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git");
    if !repository.starts_with("https://github.com/") {
        return Err(format!(
            "Expected a GitHub repository URL in crates/tgv/Cargo.toml, got {repository:?}"
        )
        .into());
    }

    Ok(format!(
        "```sh\ncurl --proto '=https' --tlsv1.2 -LsSf {repository}/releases/latest/download/{name}-installer.sh | sh\n```\n"
    ))
}
