use crate::tracks::UcscHost;
use crate::{
    alignment::{QualityEncodingSetting, is_url},
    error::Error,
    reference::Reference,
};
use clap::ValueEnum;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, ValueEnum, Default)]
pub enum BackendType {
    /// Always use UCSC DB / API.
    Ucsc,

    /// Always use local database.
    Local,

    /// If local cache is available, use it. Otherwise, use UCSC DB / API.
    #[default]
    Default,
}

/// Where the BAM file is stored.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum BamSource {
    /// File on the local filesystem.
    Local,

    /// File on AWS S3 or S3-compatible object storage.
    S3,
}

/// Alignment input file with the auxiliary files required to read it.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum AlignmentPath {
    /// BAM file with its .bai index and the source indicating where it lives.
    Bam {
        path: String,
        index: String,
        source: BamSource,
    },

    /// CRAM file with its .crai index and the reference sequence that decodes it.
    Cram {
        path: String,
        crai: String,
        reference: CramReference,
    },
}

/// The reference sequence that decodes a CRAM file's records.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum CramReference {
    /// An indexed FASTA file for this CRAM file, separate from the viewer's reference.
    Fasta { path: String, index: String },

    /// The viewer's reference: a `-g` FASTA or 2bit file, or the local 2bit files of a UCSC
    /// genome. Contig names are matched through the contig header's aliases.
    Genome,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum FilePath {
    AlignmentPath(AlignmentPath),
    VariantPath(String),
    BedPath(String),
    SignalPath(String),
    /// A BED track created in the viewer, which has no file until it is first written. The
    /// number makes its name, such as `untitled-1`.
    UntitledBed(u32),
}

impl FilePath {
    /// The data file's path or URL, without its index. `None` for a track without a file.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::AlignmentPath(AlignmentPath::Bam { path, .. })
            | Self::AlignmentPath(AlignmentPath::Cram { path, .. })
            | Self::VariantPath(path)
            | Self::BedPath(path)
            | Self::SignalPath(path) => Some(path),
            Self::UntitledBed(_) => None,
        }
    }
}

/// Shows the path, or the name of a track without a file.
impl fmt::Display for FilePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UntitledBed(number) => write!(f, "untitled-{number}"),
            _ => f.write_str(
                self.path()
                    .expect("tracks other than untitled ones have a path"),
            ),
        }
    }
}

/// The last component of a file path or URL, for labels and messages.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// Dataset settings: the reference and how to reach its services. The files a dataset shows
/// are not settings; `TrackRegistry` records them.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Settings {
    pub reference: Reference,
    pub backend: BackendType,

    pub ucsc_host: UcscHost,

    pub cache_dir: String,

    /// The base-quality encoding of every alignment file.
    pub quality_encoding: QualityEncodingSetting,

    pub min_mapq: u8,
    //pub palette: Palette,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            reference: Reference::default(),
            backend: BackendType::default(), // Default backend
            ucsc_host: UcscHost::default(),
            cache_dir: shellexpand::tilde("~/.tgv").to_string(),
            quality_encoding: QualityEncodingSetting::default(),
            min_mapq: 0,
        }
    }
}

/// Variant file extensions. Bgzipped VCF files with a `.tbi` or `.csi` index, and BCF files
/// with a `.csi` index, are read by region.
pub const VARIANT_EXTENSIONS: [&str; 4] = [".vcf", ".vcf.gz", ".vcf.bgz", ".bcf"];

/// BED file extensions. Bgzipped BED files with a `.tbi` or `.csi` index, and bigBed files,
/// are read by region.
pub const BED_EXTENSIONS: [&str; 4] = [".bed", ".bed.gz", ".bb", ".bigbed"];

/// Signal file extensions. bigWig files, and bgzipped bedGraph files with a `.tbi` or `.csi`
/// index, are read by region.
pub const SIGNAL_EXTENSIONS: [&str; 6] =
    [".bw", ".bigwig", ".bedgraph", ".bedgraph.gz", ".bdg", ".bg"];

/// Classify input files and build the track paths.
///
/// Returns file paths in the same order as the input paths.
pub fn classify_and_build_tracks(files: &[String]) -> Result<Vec<FilePath>, Error> {
    for file in files {
        let lower = file.to_lowercase();
        if lower.ends_with(".fa")
            || lower.ends_with(".fasta")
            || lower.ends_with(".fa.gz")
            || lower.ends_with(".fasta.gz")
            || lower.ends_with(".fna")
            || lower.ends_with(".fna.gz")
        {
            return Err(Error::CliError(
                "FASTA reference files must be passed with -g/--reference, not as positional input files.".to_string(),
            ));
        } else if !(lower.ends_with(".bam")
            || lower.ends_with(".cram")
            || VARIANT_EXTENSIONS
                .iter()
                .any(|extension| lower.ends_with(extension))
            || BED_EXTENSIONS
                .iter()
                .any(|extension| lower.ends_with(extension))
            || SIGNAL_EXTENSIONS
                .iter()
                .any(|extension| lower.ends_with(extension)))
        {
            return Err(Error::CliError(format!(
                "Unrecognized file format: {}. Supported track formats: .bam, .cram, {}, {}, {}. Use -g for custom FASTA or 2bit reference genomes.",
                file,
                VARIANT_EXTENSIONS.join(", "),
                BED_EXTENSIONS.join(", "),
                SIGNAL_EXTENSIONS.join(", "),
            )));
        }
    }

    let mut file_paths = Vec::new();
    for file in files {
        let lower = file.to_lowercase();
        if lower.ends_with(".bam") {
            let index = format!("{file}.bai");
            file_paths.push(FilePath::AlignmentPath(AlignmentPath::Bam {
                path: file.clone(),
                index,
                source: if is_url(file.as_str()) {
                    BamSource::S3
                } else {
                    BamSource::Local
                },
            }));
        } else if lower.ends_with(".cram") {
            if is_url(file) {
                return Err(Error::UnsupportedRemoteFormat {
                    url: file.clone(),
                    format: "CRAM",
                });
            }
            file_paths.push(FilePath::AlignmentPath(AlignmentPath::Cram {
                path: file.clone(),
                crai: format!("{file}.crai"),
                reference: CramReference::Genome,
            }));
        } else if VARIANT_EXTENSIONS
            .iter()
            .any(|extension| lower.ends_with(extension))
        {
            file_paths.push(FilePath::VariantPath(file.clone()));
        } else if BED_EXTENSIONS
            .iter()
            .any(|extension| lower.ends_with(extension))
        {
            file_paths.push(FilePath::BedPath(file.clone()));
        } else if SIGNAL_EXTENSIONS
            .iter()
            .any(|extension| lower.ends_with(extension))
        {
            file_paths.push(FilePath::SignalPath(file.clone()));
        }
    }

    Ok(file_paths)
}
