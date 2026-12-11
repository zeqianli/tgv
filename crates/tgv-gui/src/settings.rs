use clap::Parser;
use gv_core::reference::Reference;
use gv_viewer::session::SessionFile;
pub use gv_viewer::settings::{Settings, ViewerArgs};

#[derive(Parser, Clone)]
#[command(author, version, about = "Explore genomes in a window, with TGV's keys.", long_about = None)]
pub struct Cli {
    #[command(flatten)]
    pub viewer: ViewerArgs,
}

impl TryFrom<Cli> for Settings {
    type Error = gv_viewer::Error;
    fn try_from(cli: Cli) -> Result<Self, gv_viewer::Error> {
        Settings::try_from(&cli.viewer)
    }
}

pub fn invalid_reference_message(reference: &str) -> String {
    format!("Could not open reference \"{reference}\"; defaulted to hg38.")
}

pub fn resolve_settings(mut cli: Cli) -> Result<(Settings, Option<String>), crate::Error> {
    let mut fallback_message = None;
    let settings = match cli.viewer.resume_path() {
        Some(path) => {
            let mut session =
                SessionFile::from_path(&path).map_err(|source| crate::Error::ResumeSession {
                    path: path.clone(),
                    source,
                })?;
            let cli_overrides_reference = cli.viewer.no_reference || cli.viewer.reference.is_some();
            if let Err(error) = session.genome.parse::<Reference>() {
                if !cli_overrides_reference {
                    log::warn!(
                        "Could not parse session reference {}: {error}; defaulting to hg38",
                        session.genome
                    );
                    fallback_message = Some(invalid_reference_message(&session.genome));
                }
                session.genome = Reference::HG38.to_string();
            }
            let mut settings =
                Settings::try_from(session).map_err(|source| crate::Error::ResumeSession {
                    path: path.clone(),
                    source,
                })?;
            log::info!("Resumed session from {}", path.display());
            if !cli.viewer.no_reference
                && let Some(raw_reference) = cli.viewer.reference.as_deref()
                && let Err(error) = raw_reference.parse::<Reference>()
            {
                log::warn!(
                    "Could not parse reference {raw_reference}: {error}; defaulting to hg38"
                );
                fallback_message = Some(invalid_reference_message(raw_reference));
                cli.viewer.reference = Some(Reference::HG38.to_string());
            }
            cli.viewer.apply_overrides(&mut settings)?;
            settings.session_path = Some(path);
            settings
        }
        None => {
            if !cli.viewer.no_reference
                && let Some(raw_reference) = cli.viewer.reference.as_deref()
                && let Err(error) = raw_reference.parse::<Reference>()
            {
                log::warn!(
                    "Could not parse reference {raw_reference}: {error}; defaulting to hg38"
                );
                fallback_message = Some(invalid_reference_message(raw_reference));
                cli.viewer.reference = Some(Reference::HG38.to_string());
            }
            Settings::try_from(cli)?
        }
    };
    Ok((settings, fallback_message))
}
