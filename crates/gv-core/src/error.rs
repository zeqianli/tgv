use bigtools::{BBIReadError, BigBedReadOpenError, BigWigReadOpenError, ZoomIntervalError};
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
#[allow(clippy::enum_variant_names)]
pub enum Error {
    #[error(transparent)]
    Hgvs(#[from] crate::hgvs::HgvsError),

    #[error("CLI error: {0}")]
    CliError(String),

    #[error("Ucsc API IO error: {0}")]
    UcscApiIOError(#[from] reqwest::Error),

    #[error("SQLx error: {0}")]
    SqlxError(#[from] sqlx::Error),

    #[error(
        "The UCSC MariaDB download and HTTPS fallback failed. MariaDB: {mysql}. HTTPS: {https}."
    )]
    UcscDownloadFallbackError {
        mysql: Box<Error>,
        https: Box<Error>,
    },

    #[error("Failed to {operation} from {url}: {source}")]
    UcscHttpRequestError {
        operation: &'static str,
        url: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("Failed to read the UCSC HTTPS dump for table {table} from {url}: {source}")]
    UcscTableReadError {
        table: String,
        url: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to {operation} {}: {source}", path.display())]
    FileOperationError {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON serialization error: {0}")]
    JsonSerializationError(#[from] serde_json::Error),

    #[error("File IO error: {0}")]
    FileIOError(#[from] std::io::Error),

    #[error("Logging error: {0}")]
    LoggingError(#[from] crate::logging::LoggingError),

    #[error("IO Error: {0}")]
    IOError(String),

    #[error("State error: {0}")]
    StateError(String),

    #[error("Parsing error: {0}")]
    ParsingError(String),

    #[error("Value error: {0}")]
    ValueError(String),

    #[error("2bit file parsing error: {0}")]
    TwoBitFileParsingError(#[from] twobit::Error),

    #[error("BigBed file parsing error: {0}")]
    BigBedFileParsingError(#[from] BigBedReadOpenError),

    #[error("BigBed interal parsing error: {0}")]
    BigBedIntervalError(#[from] BBIReadError),

    #[error("UTF-8 decoding error: {0}")]
    Utf8DecodingError(#[from] std::string::FromUtf8Error),

    #[error("UTF-8 decoding error: {0}")]
    BorrowedUtf8DecodingError(#[from] std::str::Utf8Error),

    #[error("ParseInt error {0}")]
    ParseIntError(#[from] std::num::ParseIntError),

    #[error("an Interval must have a Range with a positive width")]
    InvalidRange,

    #[error("The {column} column has a missing value")]
    NullValue { column: &'static str },

    #[error("Invalid noodles position: {0}")]
    NoodlesPositionError(#[from] noodles::core::position::TryFromIntError),

    #[error("Noodles parse error")]
    NoodlesParseError(#[from] noodles::core::region::ParseError),

    #[error("Failed to {operation} {url}: {source}")]
    ObjectStorage {
        operation: &'static str,
        url: String,
        // Boxed because `opendal::Error` would make every `Error` large.
        #[source]
        source: Box<opendal::Error>,
    },

    #[error("Failed to {operation} {url}: {source}")]
    ObjectStorageRead {
        operation: &'static str,
        url: String,
        #[source]
        source: std::io::Error,
    },

    #[error("{url} is not a valid S3 URL: {reason}. Use s3://<bucket>/<key>.")]
    InvalidObjectUrl { url: String, reason: &'static str },

    #[error(
        "{url}: remote {format} files are not supported yet. Download the file and open it locally."
    )]
    UnsupportedRemoteFormat { url: String, format: &'static str },

    #[error("Cannot write {url}: tgv writes BED files to local paths. Use :w <path>.")]
    RemoteBedWrite { url: String },

    #[error("Not a file: {0}")]
    NotAFile(String),

    #[error(
        "{name} is read-only: tgv edits BED files that load whole (.bed and unindexed .bed.gz)."
    )]
    ReadOnlyBed { name: String },

    #[error("{name} is not a BED track.")]
    NotBedTrack { name: String },

    #[error("{name} has no file name. Use :w <path>.")]
    UntitledTrack { name: String },

    #[error("No more features in {name}.")]
    NoMoreFeatures { name: String },

    #[error("{file} needs an index: {index}")]
    MissingIndex { file: String, index: String },

    #[error("Couldn't open the bigWig {path}: {source}")]
    BigWigOpen {
        path: String,
        #[source]
        source: BigWigReadOpenError,
    },

    #[error("Couldn't read the bigWig {path}: {source}")]
    BigWigRead {
        path: String,
        #[source]
        source: BBIReadError,
    },

    #[error("Couldn't read zoom level {reduction_level} of the bigWig {path}: {source}")]
    BigWigZoom {
        path: String,
        reduction_level: u64,
        #[source]
        source: ZoomIntervalError,
    },

    #[error("{path} has an invalid bedGraph line ({reason}): {line:?}")]
    InvalidBedGraphLine {
        path: String,
        line: String,
        reason: &'static str,
    },

    #[error("{path} has an invalid wiggle line ({reason}): {line:?}")]
    InvalidWigLine {
        path: String,
        line: String,
        reason: &'static str,
    },

    #[error("{file} needs the reference sequence of {contig} to decode its records, but {reason}.")]
    CramReferenceUnavailable {
        file: String,
        contig: String,
        reason: crate::alignment::CramReferenceGap,
    },

    #[error(
        "The reference sequence of {contig} doesn't match the one {file} was compressed with. Pass the FASTA it was aligned to with -g."
    )]
    CramReferenceMismatch { file: String, contig: String },

    #[error("Failed to open reference {reference}: {source}")]
    ReferenceOpen {
        reference: String,
        #[source]
        source: Box<Error>,
    },

    #[error("Alignment Parse error")]
    AlignmentParseError(String),

    #[error("Polars error: {0}")]
    PolarsError(#[from] polars::error::PolarsError),

    #[error("Failed to parse base modifications for alignment read {read_id}: {message}")]
    AlignmentBaseModifications { read_id: u64, message: String },

    #[error(
        "Cannot sort alignment by base at position {position}: the loaded alignment region is {loaded_left}-{loaded_right}."
    )]
    AlignmentSortPositionNotLoaded {
        position: u64,
        loaded_left: u64,
        loaded_right: u64,
    },
}
