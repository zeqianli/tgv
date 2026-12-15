use crate::tracks::UcscHost;
use crate::{
    alignment::{QualityEncodingSetting, is_url},
    error::Error,
    formats::{FileFormat, FormatCategory, RemoteSupport},
    reference::Reference,
};
use clap::ValueEnum;
use std::{borrow::Cow, fmt};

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
    WigPath(String),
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
            | Self::WigPath(path) => Some(path),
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

pub fn expand_tilde(path: &str) -> Cow<'_, str> {
    if path != "~" && !path.starts_with("~/") && !path.starts_with("~\\") {
        return Cow::Borrowed(path);
    }
    let home = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|value| !value.is_empty());
    match home {
        Some(home) => Cow::Owned(format!("{home}{}", &path[1..])),
        None => Cow::Borrowed(path),
    }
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
            cache_dir: expand_tilde("~/.tgv").into_owned(),
            quality_encoding: QualityEncodingSetting::default(),
            min_mapq: 0,
        }
    }
}

/// Classify input files and build the track paths.
///
/// Returns file paths in the same order as the input paths.
pub fn classify_and_build_tracks(files: &[String]) -> Result<Vec<FilePath>, Error> {
    files
        .iter()
        .map(|file| {
            let Some(format) = FileFormat::from_path(file) else {
                let supported = FileFormat::ALL
                    .iter()
                    .filter(|format| format.spec().category != FormatCategory::Reference)
                    .flat_map(|format| format.spec().extensions.iter().copied())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(Error::CliError(format!(
                    "Unrecognized file format: {file}. Supported track formats: {supported}. Use -g for custom FASTA or 2bit reference genomes."
                )));
            };
            let spec = format.spec();
            if spec.category == FormatCategory::Reference {
                return Err(Error::CliError(format!(
                    "{} reference files must be passed with -g/--reference, not as positional input files.",
                    spec.name
                )));
            }
            if is_url(file) && spec.remote == RemoteSupport::LocalOnly {
                return Err(Error::UnsupportedRemoteFormat {
                    url: file.clone(),
                    format: spec.name,
                });
            }
            match format {
                FileFormat::Bam => Ok(FilePath::AlignmentPath(AlignmentPath::Bam {
                    path: file.clone(),
                    index: format!("{file}.bai"),
                    source: if is_url(file) {
                        BamSource::S3
                    } else {
                        BamSource::Local
                    },
                })),
                FileFormat::Cram => Ok(FilePath::AlignmentPath(AlignmentPath::Cram {
                    path: file.clone(),
                    crai: format!("{file}.crai"),
                    reference: CramReference::Genome,
                })),
                FileFormat::Vcf | FileFormat::BgzippedVcf | FileFormat::Bcf => {
                    Ok(FilePath::VariantPath(file.clone()))
                }
                FileFormat::Bed | FileFormat::BgzippedBed | FileFormat::BigBed => {
                    Ok(FilePath::BedPath(file.clone()))
                }
                FileFormat::BigWig
                | FileFormat::BedGraph
                | FileFormat::BgzippedBedGraph
                | FileFormat::Wiggle => Ok(FilePath::WigPath(file.clone())),
                FileFormat::Fasta | FileFormat::TwoBit => unreachable!(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(
        "reads.bam",
        FilePath::AlignmentPath(AlignmentPath::Bam {
            path: "reads.bam".to_owned(),
            index: "reads.bam.bai".to_owned(),
            source: BamSource::Local,
        })
    )]
    #[case(
        "s3://bucket/reads.bam",
        FilePath::AlignmentPath(AlignmentPath::Bam {
            path: "s3://bucket/reads.bam".to_owned(),
            index: "s3://bucket/reads.bam.bai".to_owned(),
            source: BamSource::S3,
        })
    )]
    #[case(
        "reads.cram",
        FilePath::AlignmentPath(AlignmentPath::Cram {
            path: "reads.cram".to_owned(),
            crai: "reads.cram.crai".to_owned(),
            reference: CramReference::Genome,
        })
    )]
    #[case("calls.vcf", FilePath::VariantPath("calls.vcf".to_owned()))]
    #[case("calls.vcf.gz", FilePath::VariantPath("calls.vcf.gz".to_owned()))]
    #[case("calls.vcf.bgz", FilePath::VariantPath("calls.vcf.bgz".to_owned()))]
    #[case("s3://bucket/calls.bcf", FilePath::VariantPath("s3://bucket/calls.bcf".to_owned()))]
    #[case("peaks.bed", FilePath::BedPath("peaks.bed".to_owned()))]
    #[case("s3://bucket/peaks.bed.gz", FilePath::BedPath("s3://bucket/peaks.bed.gz".to_owned()))]
    #[case("genes.bb", FilePath::BedPath("genes.bb".to_owned()))]
    #[case("genes.bigbed", FilePath::BedPath("genes.bigbed".to_owned()))]
    #[case("signal.bw", FilePath::WigPath("signal.bw".to_owned()))]
    #[case("signal.bigwig", FilePath::WigPath("signal.bigwig".to_owned()))]
    #[case("signal.bedgraph", FilePath::WigPath("signal.bedgraph".to_owned()))]
    #[case("signal.bdg", FilePath::WigPath("signal.bdg".to_owned()))]
    #[case("signal.bg", FilePath::WigPath("signal.bg".to_owned()))]
    #[case("signal.bedgraph.gz", FilePath::WigPath("signal.bedgraph.gz".to_owned()))]
    #[case("signal.wig", FilePath::WigPath("signal.wig".to_owned()))]
    #[case("signal.wiggle", FilePath::WigPath("signal.wiggle".to_owned()))]
    fn classify_builds_expected_track_path(#[case] input: &str, #[case] expected: FilePath) {
        let classified = classify_and_build_tracks(&[input.to_owned()]).unwrap();
        assert_eq!(classified, vec![expected]);
    }

    #[test]
    fn classify_preserves_input_order() {
        let inputs = vec![
            "signal.bw".to_owned(),
            "reads.bam".to_owned(),
            "peaks.bed".to_owned(),
            "calls.vcf.gz".to_owned(),
        ];
        let classified = classify_and_build_tracks(&inputs).unwrap();
        let paths: Vec<Option<&str>> = classified.iter().map(FilePath::path).collect();
        assert_eq!(
            paths,
            vec![
                Some("signal.bw"),
                Some("reads.bam"),
                Some("peaks.bed"),
                Some("calls.vcf.gz"),
            ]
        );
    }

    #[rstest]
    #[case("genome.fa", "FASTA")]
    #[case("genome.fasta.gz", "FASTA")]
    #[case("genome.fna", "FASTA")]
    #[case("hg38.2bit", "2bit")]
    fn classify_rejects_reference_files_as_tracks(#[case] input: &str, #[case] format_name: &str) {
        let error = classify_and_build_tracks(&[input.to_owned()]).unwrap_err();
        match error {
            Error::CliError(message) => {
                assert!(message.contains(format_name), "{message}");
                assert!(message.contains("-g/--reference"), "{message}");
            }
            other => panic!("expected CliError, got {other:?}"),
        }
    }

    #[rstest]
    #[case("s3://bucket/reads.cram", "CRAM")]
    #[case("https://example.org/reads.cram", "CRAM")]
    #[case("s3://bucket/genes.bb", "bigBed")]
    #[case("s3://bucket/genes.bigbed", "bigBed")]
    #[case("s3://bucket/signal.bw", "bigWig")]
    #[case("s3://bucket/signal.bigwig", "bigWig")]
    #[case("s3://bucket/signal.bedgraph", "bedGraph")]
    #[case("s3://bucket/signal.bdg", "bedGraph")]
    #[case("s3://bucket/signal.bg", "bedGraph")]
    #[case("s3://bucket/signal.bedgraph.gz", "bedGraph (bgzipped)")]
    #[case("s3://bucket/signal.wig", "wiggle")]
    #[case("s3://bucket/signal.wiggle", "wiggle")]
    fn classify_rejects_unsupported_remote_formats(
        #[case] input: &str,
        #[case] expected_format: &str,
    ) {
        let error = classify_and_build_tracks(&[input.to_owned()]).unwrap_err();
        match error {
            Error::UnsupportedRemoteFormat { url, format } => {
                assert_eq!(url, input);
                assert_eq!(format, expected_format);
            }
            other => panic!("expected UnsupportedRemoteFormat, got {other:?}"),
        }
    }

    #[rstest]
    #[case("notes.txt")]
    #[case("reads.bam.bai")]
    #[case("archive.gz")]
    fn classify_rejects_unrecognized_files(#[case] input: &str) {
        let error = classify_and_build_tracks(&[input.to_owned()]).unwrap_err();
        match error {
            Error::CliError(message) => {
                assert!(message.contains("Unrecognized file format"), "{message}");
                assert!(message.contains(".bam"), "{message}");
                assert!(message.contains(".bw"), "{message}");
            }
            other => panic!("expected CliError, got {other:?}"),
        }
    }
}
