//! Session file support: read and write `~/.tgv/sessions/*.toml`.

use crate::message::NavigationAction;
use crate::{
    colors::DARK_THEME, message::Action, settings::Settings, viewer::Viewer, viewport::Scale,
};
use gv_core::{
    alignment::is_url,
    message::Movement,
    prelude::*,
    settings::{AlignmentPath, BackendType, BamSource, CramReference, SIGNAL_EXTENSIONS},
    tracks::UcscHost,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MIN_SUPPORTED_VERSION: u32 = 1;
const CURRENT_VERSION: u32 = 2;

#[derive(Debug, Serialize, Deserialize)]
pub struct SessionFile {
    pub version: u32,
    pub locus: String,
    /// A [`Reference`] in its displayed form, parsed when the session becomes settings.
    pub genome: String,
    /// `"us"`, `"eu"`, or `"auto"`. Resolved to a concrete host on load.
    pub ucsc_host: UcscHost,
    /// Bases per screen unit: a terminal column, or a pixel. The terminal UI rounds it to a
    /// whole number of bases.
    pub zoom: f64,
    #[serde(default)]
    pub tracks: Vec<TrackEntry>,
}

/// One entry in the `[[tracks]]` array.
#[derive(Debug, Serialize, Deserialize)]
pub struct TrackEntry {
    pub path: String,
    /// Index file. Inferred from `path` when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// CRAM only: FASTA reference used for decoding (separate from the viewer reference).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// CRAM only: `.fai` index for the decoding FASTA. Inferred as `reference + ".fai"` when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_index: Option<String>,
}

// ─── AlignmentPath → TrackEntry ─────────────────────────────────────────────

impl TryFrom<&AlignmentPath> for TrackEntry {
    type Error = crate::Error;

    fn try_from(ap: &AlignmentPath) -> Result<Self, crate::Error> {
        match ap {
            AlignmentPath::Bam { path, index, .. } => Ok(TrackEntry {
                path: path.clone(),
                index: Some(index.clone()),
                reference: None,
                reference_index: None,
            }),
            AlignmentPath::Cram {
                path,
                crai,
                reference,
            } => {
                let (reference, reference_index) = match reference {
                    CramReference::Fasta { path, index } => {
                        (Some(path.clone()), Some(index.clone()))
                    }
                    CramReference::Genome => (None, None),
                };
                Ok(TrackEntry {
                    path: path.clone(),
                    index: Some(crai.clone()),
                    reference,
                    reference_index,
                })
            }
        }
    }
}

// ─── I/O ────────────────────────────────────────────────────────────────────

impl SessionFile {
    /// Resolve a session name or path.
    ///
    /// - Starts with `~`, contains `/`, or ends with `.toml` → treated as a path, and `~` is expanded.
    /// - Otherwise → `~/.tgv/sessions/<name>.toml`.
    pub fn resolve_path(name: &str) -> PathBuf {
        let raw = if name.starts_with('~') || name.contains('/') || name.ends_with(".toml") {
            name.to_string()
        } else {
            format!("~/.tgv/sessions/{name}.toml")
        };
        PathBuf::from(shellexpand::tilde(&raw).as_ref())
    }

    /// Read and parse a session file from `path`.
    pub fn from_path(path: &Path) -> Result<Self, crate::Error> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    /// Parse a session file from a TOML string.
    pub fn parse(content: &str) -> Result<Self, crate::Error> {
        let session: Self = toml::from_str(content).map_err(crate::Error::ParseSession)?;
        if !(MIN_SUPPORTED_VERSION..=CURRENT_VERSION).contains(&session.version) {
            return Err(crate::Error::UnsupportedSessionVersion {
                version: session.version,
                min: MIN_SUPPORTED_VERSION,
                max: CURRENT_VERSION,
            });
        }
        Ok(session)
    }

    /// Serialize `self` to TOML and write it to `path`, creating parent directories as needed.
    pub fn write_to_path(&self, path: &Path) -> Result<(), crate::Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self).map_err(crate::Error::SerializeSession)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}

// ─── Locus string parsing ────────────────────────────────────────────────────

/// Parse a locus string (`"chr1:100"` or a gene name) into initial movement messages.
pub fn parse_locus(locus: &str) -> Result<Vec<Action>, crate::Error> {
    let parts: Vec<&str> = locus.split(':').collect();
    match parts.len() {
        1 => Ok(vec![Action::Navigate(NavigationAction::Move(
            Movement::Gene(locus.to_string()),
        ))]),
        2 => parts[1]
            .parse::<u64>()
            .map(|n| {
                vec![Action::Navigate(NavigationAction::Move(
                    Movement::ContigNamePosition(parts[0].to_string(), n),
                ))]
            })
            .map_err(|_| crate::Error::InvalidLocus(locus.to_string())),
        _ => Err(crate::Error::InvalidLocus(locus.to_string())),
    }
}

// ─── SessionFile → Settings ──────────────────────────────────────────────────

impl TryFrom<SessionFile> for Settings {
    type Error = crate::Error;

    fn try_from(session: SessionFile) -> Result<Self, crate::Error> {
        let initial_actions = parse_locus(&session.locus)?;

        let mut file_paths = Vec::new();

        for track in session.tracks {
            let lower = track.path.to_lowercase();
            if lower.ends_with(".bam") {
                let index = track.index.unwrap_or_else(|| format!("{}.bai", track.path));
                file_paths.push(FilePath::AlignmentPath(AlignmentPath::Bam {
                    source: if is_url(&track.path) {
                        BamSource::S3
                    } else {
                        BamSource::Local
                    },
                    path: track.path,
                    index,
                }));
            } else if lower.ends_with(".cram") {
                let crai = track
                    .index
                    .unwrap_or_else(|| format!("{}.crai", track.path));
                let reference = match track.reference {
                    Some(path) => CramReference::Fasta {
                        index: track
                            .reference_index
                            .unwrap_or_else(|| format!("{path}.fai")),
                        path,
                    },
                    None => CramReference::Genome,
                };
                file_paths.push(FilePath::AlignmentPath(AlignmentPath::Cram {
                    path: track.path,
                    crai,
                    reference,
                }));
            } else if lower.ends_with(".vcf") || lower.ends_with(".vcf.gz") {
                file_paths.push(FilePath::VariantPath(track.path));
            } else if lower.ends_with(".bed") || lower.ends_with(".bed.gz") {
                file_paths.push(FilePath::BedPath(track.path));
            } else if SIGNAL_EXTENSIONS
                .iter()
                .any(|extension| lower.ends_with(extension))
            {
                file_paths.push(FilePath::SignalPath(track.path));
            }
        }

        Ok(Settings {
            core: gv_core::settings::Settings {
                reference: session
                    .genome
                    .parse()
                    .map_err(|e| crate::Error::InvalidGenome {
                        genome: session.genome.clone(),
                        source: e,
                    })?,
                backend: BackendType::Default,
                ucsc_host: session.ucsc_host,
                cache_dir: gv_core::settings::Settings::default().cache_dir,
                quality_encoding: Default::default(),
                min_mapq: 0,
            },
            files: file_paths,
            initial_actions,
            zoom: Some(session.zoom),
            test_mode: false,
            debug: false,
            palette: DARK_THEME,
            session_path: None,
        })
    }
}

// ─── Viewer → SessionFile ────────────────────────────────────────────────────

/// Snapshot the current [`Viewer`] state into a [`SessionFile`].
///
/// The locus is taken from `viewer.viewport.focus` (the live viewport position),
/// not from `viewer.settings.initial_actions`.
impl<Z: Scale> TryFrom<&Viewer<Z>> for SessionFile {
    type Error = crate::Error;

    fn try_from(app: &Viewer<Z>) -> Result<Self, crate::Error> {
        let locus = app
            .viewport
            .focus
            .to_locus_str(&app.dataset.view.contig_header)?;

        let mut tracks = Vec::new();

        // The display order includes files opened since startup and leaves out removed ones.
        // Untitled tracks have no file to point to, so they are left out.
        for &id in &app.track_order {
            match &app.dataset.tracks.get(id).file_path {
                FilePath::AlignmentPath(alignment_path) => {
                    tracks.push(TrackEntry::try_from(alignment_path)?);
                }
                FilePath::VariantPath(path)
                | FilePath::BedPath(path)
                | FilePath::SignalPath(path) => {
                    tracks.push(TrackEntry {
                        path: path.clone(),
                        index: None,
                        reference: None,
                        reference_index: None,
                    });
                }
                FilePath::UntitledBed(_) => {}
            }
        }

        Ok(SessionFile {
            version: CURRENT_VERSION,
            locus,
            genome: app.settings.core.reference.to_string(),
            ucsc_host: app.settings.core.ucsc_host.clone(),
            zoom: app.viewport.zoom.bases_per_unit(),
            tracks,
        })
    }
}
