use crate::message::NavigationAction;
use crate::{
    colors::DARK_THEME, message::Action, settings::Settings, viewer::Viewer, viewport::Scale,
};
use gv_core::{
    alignment::is_url,
    formats::FileFormat,
    message::Movement,
    prelude::*,
    settings::{AlignmentPath, BackendType, BamSource, CramReference, expand_tilde},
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
    pub genome: String,
    pub ucsc_host: UcscHost,
    pub zoom: f64,
    #[serde(default)]
    pub tracks: Vec<TrackEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrackEntry {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_index: Option<String>,
}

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

impl SessionFile {
    pub fn resolve_path(name: &str) -> PathBuf {
        let raw = if name.starts_with('~') || name.contains('/') || name.ends_with(".toml") {
            name.to_string()
        } else {
            format!("~/.tgv/sessions/{name}.toml")
        };
        PathBuf::from(expand_tilde(&raw).as_ref())
    }

    pub fn from_path(path: &Path) -> Result<Self, crate::Error> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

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

    pub fn write_to_path(&self, path: &Path) -> Result<(), crate::Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self).map_err(crate::Error::SerializeSession)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}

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

impl TryFrom<SessionFile> for Settings {
    type Error = crate::Error;

    fn try_from(session: SessionFile) -> Result<Self, crate::Error> {
        let initial_actions = parse_locus(&session.locus)?;

        let mut file_paths = Vec::new();

        for track in session.tracks {
            match FileFormat::from_path(&track.path) {
                Some(FileFormat::Bam) => {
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
                }
                Some(FileFormat::Cram) => {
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
                }
                Some(FileFormat::Vcf | FileFormat::BgzippedVcf | FileFormat::Bcf) => {
                    file_paths.push(FilePath::VariantPath(track.path));
                }
                Some(FileFormat::Bed | FileFormat::BgzippedBed | FileFormat::BigBed) => {
                    file_paths.push(FilePath::BedPath(track.path));
                }
                Some(
                    FileFormat::BigWig
                    | FileFormat::BedGraph
                    | FileFormat::BgzippedBedGraph
                    | FileFormat::Wiggle,
                ) => {
                    file_paths.push(FilePath::WigPath(track.path));
                }
                Some(FileFormat::Fasta | FileFormat::TwoBit) | None => {}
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

impl<Z: Scale> TryFrom<&Viewer<Z>> for SessionFile {
    type Error = crate::Error;

    fn try_from(app: &Viewer<Z>) -> Result<Self, crate::Error> {
        let locus = app
            .viewport
            .focus
            .to_locus_str(&app.dataset.view.contig_header)?;

        let mut tracks = Vec::new();

        for &id in &app.track_order.ids {
            match &app.dataset.tracks.get(id).file_path {
                FilePath::AlignmentPath(alignment_path) => {
                    tracks.push(TrackEntry::try_from(alignment_path)?);
                }
                FilePath::VariantPath(path) | FilePath::BedPath(path) | FilePath::WigPath(path) => {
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
