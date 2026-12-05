use crate::{
    contig_header::ContigHeader, error::Error, sequence::SequenceRepositoryEnum,
    settings::CramReference,
};
use noodles::core::Region;
use noodles::fasta::{
    self, fai,
    io::{BufReader as FastaBufReader, IndexedReader, indexed_reader::Builder as FastaBuilder},
    record::{Definition, Sequence},
    repository::Adapter,
};
use noodles::sam::Header;
use std::{collections::HashMap, fs::File, io, path::Path};
use twobit::TwoBitFile;

const CHECKSUM_MISMATCH: &str = "reference sequence checksum mismatch";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CramReferenceGap {
    #[error("tgv has no reference. Pass the FASTA it was aligned to with -g")]
    NoReference,

    #[error(
        "{0} isn't downloaded. Run `tgv download {0}`, or pass the FASTA it was aligned to with -g"
    )]
    NotDownloaded(String),

    #[error("the reference doesn't have it. Pass the FASTA it was aligned to with -g")]
    MissingContig,
}

enum Source {
    Fasta(IndexedReader<FastaBufReader<File>>),
    TwoBit {
        files: Vec<TwoBitFile<io::BufReader<File>>>,
        contig_files: HashMap<String, usize>,
    },
    Unavailable(CramReferenceGap),
}

pub(super) struct CramReferenceAdapter {
    source: Source,
    names: HashMap<Vec<u8>, String>,
}

impl CramReferenceAdapter {
    pub(super) fn new(
        reference: &CramReference,
        cram_header: &Header,
        sequence_service: Option<&SequenceRepositoryEnum>,
        contig_header: &ContigHeader,
    ) -> Result<Self, Error> {
        let open_fasta = |path: &str, index: &str| -> Result<Source, Error> {
            let index = fai::fs::read(index).map_err(|source| Error::FileOperationError {
                operation: "read the FASTA index",
                path: index.into(),
                source,
            })?;
            FastaBuilder::default()
                .set_index(index)
                .build_from_path(path)
                .map(Source::Fasta)
                .map_err(|source| Error::FileOperationError {
                    operation: "open the FASTA",
                    path: path.into(),
                    source,
                })
        };
        Ok(match reference {
            CramReference::Fasta { path, index } => Self {
                source: open_fasta(path, index)?,
                names: HashMap::new(),
            },
            CramReference::Genome => {
                let source = match sequence_service {
                    Some(SequenceRepositoryEnum::IndexedFasta(repository)) => {
                        open_fasta(&repository.path, &format!("{}.fai", repository.path))?
                    }
                    Some(SequenceRepositoryEnum::TwoBit(repository)) => {
                        let mut files = Vec::with_capacity(repository.paths.len());
                        let mut contig_files = HashMap::new();
                        for path in &repository.paths {
                            let file = TwoBitFile::open(path).map_err(|error| {
                                Error::IOError(format!("Failed to open 2bit file {path}: {error}"))
                            })?;
                            for name in file.chrom_names() {
                                contig_files.insert(name, files.len());
                            }
                            files.push(file);
                        }
                        Source::TwoBit {
                            files,
                            contig_files,
                        }
                    }
                    Some(SequenceRepositoryEnum::UCSCApi(_)) => Source::Unavailable(
                        CramReferenceGap::NotDownloaded(contig_header.reference.to_string()),
                    ),
                    None => Source::Unavailable(CramReferenceGap::NoReference),
                };
                let names = cram_header
                    .reference_sequences()
                    .keys()
                    .filter_map(|cram_name| {
                        let contig = contig_header
                            .try_get_index_by_str(&cram_name.to_string())
                            .ok()?;
                        let name = contig_header.contigs[contig].get_sequence_name()?;
                        Some((cram_name.to_vec(), name.to_owned()))
                    })
                    .collect();
                Self { source, names }
            }
        })
    }

    fn read(&mut self, cram_name: &[u8]) -> io::Result<fasta::Record> {
        let name = self
            .names
            .get(cram_name)
            .cloned()
            .unwrap_or_else(|| String::from_utf8_lossy(cram_name).into_owned());
        let missing = || io::Error::new(io::ErrorKind::NotFound, CramReferenceGap::MissingContig);
        let mut sequence = match &mut self.source {
            Source::Fasta(reader) => {
                if !reader
                    .index()
                    .as_ref()
                    .iter()
                    .any(|record| record.name() == name.as_bytes())
                {
                    return Err(missing());
                }
                reader
                    .query(&Region::new(name.as_str(), ..))?
                    .sequence()
                    .as_ref()
                    .to_vec()
            }
            Source::TwoBit {
                files,
                contig_files,
            } => {
                let file = contig_files.get(&name).ok_or_else(missing)?;
                files[*file]
                    .read_sequence(&name, ..)
                    .map_err(io::Error::other)?
                    .into_bytes()
            }
            Source::Unavailable(gap) => {
                return Err(io::Error::new(io::ErrorKind::NotFound, gap.clone()));
            }
        };
        sequence.make_ascii_uppercase();
        Ok(fasta::Record::new(
            Definition::new(cram_name, None),
            Sequence::from(sequence),
        ))
    }
}

impl Adapter for CramReferenceAdapter {
    fn get(&mut self, name: &[u8]) -> Option<io::Result<fasta::Record>> {
        Some(self.read(name))
    }
}

pub(super) fn decode_error(error: io::Error, file: &str, contig: &str) -> Error {
    if let Some(gap) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<CramReferenceGap>())
    {
        return Error::CramReferenceUnavailable {
            file: file.to_owned(),
            contig: contig.to_owned(),
            reason: gap.clone(),
        };
    }
    if error.kind() == io::ErrorKind::InvalidData
        && error.to_string().starts_with(CHECKSUM_MISMATCH)
    {
        return Error::CramReferenceMismatch {
            file: file.to_owned(),
            contig: contig.to_owned(),
        };
    }
    Error::FileOperationError {
        operation: "decode the CRAM",
        path: Path::new(file).into(),
        source: error,
    }
}
