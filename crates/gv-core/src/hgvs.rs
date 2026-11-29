use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferro_hgvs::data::projection::Projector;
use ferro_hgvs::prepare::{PrepareConfig, prepare_references};
use ferro_hgvs::reference::ReferenceProvider;
use ferro_hgvs::reference::multi_fasta::MultiFastaProvider;
use ferro_hgvs::{HgvsVariant, VariantProjector, parse_hgvs};

use crate::Error;
use crate::reference::Reference;

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct GenomicSpan {
    pub contig: String,
    pub start: u64,
    pub end: u64,
}

pub fn split(input: &str) -> Option<(&str, &str)> {
    input.match_indices(':').find_map(|(index, _)| {
        let rest = &input[index + 1..];
        let mut chars = rest.chars();
        let axis = chars.next()?.to_ascii_lowercase();
        (matches!(axis, 'g' | 'c' | 'n' | 'm' | 'r' | 'p') && chars.next() == Some('.'))
            .then(|| (&input[..index], rest))
    })
}

pub fn data_dir(reference: &Reference, cache_dir: &str) -> PathBuf {
    Path::new(&reference.cache_dir(cache_dir)).join("hgvs")
}

pub fn prepare(reference: &Reference, cache_dir: &str) -> Result<(), Error> {
    let grch38 = match reference {
        Reference::Hg38 => true,
        Reference::Hg19 => false,
        _ => return Err(unsupported(reference)),
    };
    let output_dir = data_dir(reference, cache_dir);
    prepare_references(&PrepareConfig {
        output_dir: output_dir.clone(),
        download_transcripts: true,
        download_proteins: false,
        download_genome: grch38,
        download_genome_grch37: !grch38,
        download_refseqgene: false,
        download_lrg: false,
        download_cdot: grch38,
        download_cdot_grch37: !grch38,
        download_ensembl: false,
        skip_existing: true,
        genome: if grch38 { "grch38" } else { "grch37" }.to_string(),
        ..PrepareConfig::default()
    })?;

    eprintln!("Building the HGVS transcript cache...");
    MultiFastaProvider::from_manifest(output_dir.join("manifest.json"))?;
    Ok(())
}

fn unsupported(reference: &Reference) -> Error {
    Error::ValueError(format!(
        "HGVS is only available for hg38 and hg19, not {reference}."
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptHgvs {
    pub gene: Option<String>,
    pub accession: String,
    pub description: String,
    pub protein: Option<String>,
    pub preferred: bool,
}

impl TranscriptHgvs {
    pub fn label(&self) -> String {
        let gene = self.gene.as_deref().unwrap_or("-");
        match &self.protein {
            Some(protein) => format!("{gene} ({}) {} {protein}", self.accession, self.description),
            None => format!("{gene} ({}) {}", self.accession, self.description),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantHgvs {
    pub genomic_accession: String,
    pub genomic: String,
    pub transcripts: Vec<TranscriptHgvs>,
    pub reference_mismatch: Option<String>,
}

impl VariantHgvs {
    pub fn summary(&self) -> String {
        let mismatch = match &self.reference_mismatch {
            Some(genome) => format!("  (REF differs from the genome: {genome})"),
            None => String::new(),
        };
        match self.transcripts.first() {
            Some(transcript) => format!("{}  {}{mismatch}", transcript.label(), self.genomic),
            None => format!("{}{mismatch}", self.genomic),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HgvsSkip {
    #[error("HGVS doesn't describe symbolic alleles")]
    SymbolicAllele,
    #[error("HGVS: {contig} has no RefSeq accession")]
    UnmappedContig { contig: String },
    #[error("HGVS failed: {0}")]
    Failed(String),
}

#[derive(Clone, Default)]
pub enum HgvsStatus {
    Unsupported(Reference),
    NotPrepared {
        reference: Reference,
        dir: PathBuf,
    },
    #[default]
    Idle,
    Loading,
    Ready(Arc<Engine>),
    Failed(String),
}

impl HgvsStatus {
    pub fn probe(reference: &Reference, cache_dir: &str) -> Self {
        if !matches!(reference, Reference::Hg38 | Reference::Hg19) {
            return Self::Unsupported(reference.clone());
        }
        let dir = data_dir(reference, cache_dir);
        if dir.join("manifest.json").is_file() {
            Self::Idle
        } else {
            Self::NotPrepared {
                reference: reference.clone(),
                dir,
            }
        }
    }

    pub fn short(&self) -> Option<String> {
        match self {
            Self::Unsupported(_) => Some("HGVS needs hg38 or hg19".to_string()),
            Self::NotPrepared { reference, .. } => {
                Some(format!("HGVS not prepared: run `tgv download {reference}`"))
            }
            Self::Idle | Self::Loading => Some("HGVS: loading data…".to_string()),
            Self::Ready(_) => None,
            Self::Failed(_) => Some("HGVS unavailable (click for details)".to_string()),
        }
    }

    pub fn help(&self) -> Vec<String> {
        match self {
            Self::Unsupported(reference) => vec![
                format!("HGVS is only available for hg38 and hg19, not {reference}."),
                "Start tgv with one of them, such as `tgv -g hg38`.".to_string(),
            ],
            Self::NotPrepared { reference, dir } => vec![
                format!("HGVS data for {reference} is not in {}.", dir.display()),
                format!("Run `tgv download {reference}` once (about 6 GB), then restart tgv."),
            ],
            Self::Idle | Self::Loading => {
                vec!["HGVS data is loading. Open this popup again in a few seconds.".to_string()]
            }
            Self::Ready(_) => Vec::new(),
            Self::Failed(error) => vec![
                format!("HGVS data failed to load: {error}"),
                "Run `tgv download <reference>` again to repair it, then restart tgv.".to_string(),
            ],
        }
    }
}

pub struct Engine {
    chromosomes: &'static [(&'static str, &'static str)],
    provider: Arc<MultiFastaProvider>,
    projector: VariantProjector<Arc<MultiFastaProvider>>,
}

impl Engine {
    pub fn load(reference: &Reference, cache_dir: &str) -> Result<Self, Error> {
        let chromosomes = match reference {
            Reference::Hg38 => GRCH38_CHROMOSOMES,
            Reference::Hg19 => GRCH37_CHROMOSOMES,
            _ => return Err(unsupported(reference)),
        };
        let dir = data_dir(reference, cache_dir);
        let manifest = dir.join("manifest.json");
        if !manifest.is_file() {
            return Err(Error::StateError(format!(
                "HGVS data for {reference} is not prepared in {}. Run `tgv download {reference}` to enable HGVS.",
                dir.display()
            )));
        }
        let provider = Arc::new(MultiFastaProvider::from_manifest(manifest)?);
        let cdot = provider.cdot_mapper().cloned().ok_or_else(|| {
            Error::StateError(format!(
                "HGVS is unavailable: {} has no transcript models. Run `tgv download {reference}` again.",
                dir.display()
            ))
        })?;
        Ok(Self {
            chromosomes,
            projector: VariantProjector::new(Projector::new(cdot), provider.clone()),
            provider,
        })
    }

    pub fn annotate(
        &self,
        contig: &str,
        start: u64,
        reference: &str,
        alternate: &str,
        preferred: &HashSet<String>,
    ) -> Result<VariantHgvs, HgvsSkip> {
        if alternate.is_empty()
            || alternate.starts_with('<')
            || alternate.contains(['[', ']', '*', '.'])
        {
            return Err(HgvsSkip::SymbolicAllele);
        }
        let failed = |error: ferro_hgvs::FerroError| HgvsSkip::Failed(error.to_string());
        let bare = contig.strip_prefix("chr").unwrap_or(contig);
        let bare = if bare == "MT" { "M" } else { bare };
        let accession = self
            .chromosomes
            .iter()
            .find(|(_, chromosome)| *chromosome == bare)
            .map(|(accession, _)| *accession)
            .ok_or_else(|| HgvsSkip::UnmappedContig {
                contig: contig.to_string(),
            })?;
        let reference = reference.to_ascii_uppercase();
        let alternate = alternate.to_ascii_uppercase();
        let prefix = reference
            .bytes()
            .zip(alternate.bytes())
            .take_while(|(reference, alternate)| reference == alternate)
            .count();
        let suffix = reference[prefix..]
            .bytes()
            .rev()
            .zip(alternate[prefix..].bytes().rev())
            .take_while(|(reference, alternate)| reference == alternate)
            .count();
        let deleted = &reference[prefix..reference.len() - suffix];
        let inserted = &alternate[prefix..alternate.len() - suffix];
        let first = start + prefix as u64;
        let last = first + deleted.len() as u64 - 1;
        let span = if deleted.len() == 1 {
            first.to_string()
        } else {
            format!("{first}_{last}")
        };
        let edit = match (deleted.len(), inserted.len()) {
            (0, 0) => return Err(HgvsSkip::Failed("ALT is the same as REF".to_string())),
            (1, 1) => format!("{first}{deleted}>{inserted}"),
            (_, 0) => format!("{span}del"),
            (0, _) if first > 1 => format!("{}_{first}ins{inserted}", first - 1),
            (0, _) => return Err(HgvsSkip::Failed("insertion before the contig".to_string())),
            _ => format!("{span}delins{inserted}"),
        };
        let reference_mismatch = self
            .provider
            .get_genomic_sequence(accession, start - 1, start - 1 + reference.len() as u64)
            .ok()
            .map(|genome| genome.to_ascii_uppercase())
            .filter(|genome| *genome != reference);
        let variant = parse_hgvs(&format!("{accession}:g.{edit}")).map_err(failed)?;
        let projected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Ok::<_, ferro_hgvs::FerroError>((
                self.projector.project_to_genomic_normalized(&variant)?,
                self.projector.project_variant_all(&variant)?,
            ))
        }))
        .map_err(|_| HgvsSkip::Failed("the HGVS library panicked".to_string()))?
        .map_err(failed)?;
        let normalized = projected.0.to_string();
        let (genomic_accession, genomic) = split(&normalized)
            .map(|(accession, genomic)| (accession.to_string(), genomic.to_string()))
            .unwrap_or_else(|| (accession.to_string(), normalized.clone()));
        let base = |accession: &str| accession.split('.').next().unwrap_or(accession).to_string();
        let mut transcripts = projected
            .1
            .into_iter()
            .filter_map(|projection| {
                let text = projection
                    .coding
                    .as_ref()
                    .or(projection.noncoding.as_ref())?
                    .to_string();
                let description = split(&text).map_or(text.as_str(), |(_, rest)| rest);
                let protein = projection.protein.as_ref().map(|protein| {
                    let text = protein.to_string();
                    split(&text).map_or(text.clone(), |(_, rest)| rest.to_string())
                });
                let gene = projection.gene_symbol.clone().or_else(|| {
                    self.provider
                        .cdot_mapper()
                        .and_then(|cdot| cdot.get_transcript(&projection.transcript_id))
                        .and_then(|model| model.gene_name.clone())
                });
                Some(TranscriptHgvs {
                    gene,
                    preferred: preferred.contains(&base(&projection.transcript_id)),
                    description: description.to_string(),
                    protein,
                    accession: projection.transcript_id,
                })
            })
            .collect::<Vec<_>>();
        transcripts.sort_by_key(|transcript| !transcript.preferred);
        Ok(VariantHgvs {
            genomic_accession,
            genomic,
            transcripts,
            reference_mismatch,
        })
    }

    pub fn locate(&self, accession: &str, description: &str) -> Result<GenomicSpan, Error> {
        let invalid = |reason: &str| {
            Error::ParsingError(format!(
                "Invalid HGVS search {accession}:{description}: {reason}"
            ))
        };
        let genomic_axis = description.starts_with(['g', 'G']);
        let transcript = self
            .provider
            .cdot_mapper()
            .and_then(|cdot| cdot.get_transcript(accession));
        let reference = match transcript {
            Some(_) if genomic_axis => {
                return Err(invalid(
                    "g. positions need a chromosome accession, such as NC_000012.12",
                ));
            }
            Some(model) => format!("{}({accession})", model.contig),
            None if self
                .chromosomes
                .iter()
                .any(|(candidate, _)| *candidate == accession) =>
            {
                if !genomic_axis {
                    return Err(invalid("a chromosome accession only takes g. positions"));
                }
                accession.to_string()
            }
            None => return Err(invalid("the accession is not in the HGVS data")),
        };
        let description = match description
            .strip_prefix("p.")
            .or_else(|| description.strip_prefix("P."))
        {
            Some(codons) => {
                let codon = |text: &str| {
                    text.parse::<u64>()
                        .ok()
                        .filter(|codon| *codon > 0)
                        .and_then(|codon| codon.checked_mul(3))
                        .ok_or_else(|| {
                            invalid("protein search takes a codon number, such as KRAS:p.12")
                        })
                };
                let (start, end) = codons.split_once('_').unwrap_or((codons, codons));
                let (start, end) = (codon(start)?, codon(end)?);
                if end < start {
                    return Err(invalid("the range ends before it starts"));
                }
                format!("c.{}_{end}=", start - 2)
            }
            None => description.to_string(),
        };
        let expression = format!("{reference}:{description}");
        let variant = parse_hgvs(&expression)
            .or_else(|error| parse_hgvs(&format!("{expression}=")).map_err(|_| error))
            .map_err(|_| invalid("it is not a valid HGVS description"))?;
        let HgvsVariant::Genome(genomic) =
            self.projector.project_to_genomic_normalized(&variant)?
        else {
            unreachable!("projecting to the genome yields a g. variant")
        };
        let location = &genomic.loc_edit.location;
        let (Some(start), Some(end)) = (location.start.inner(), location.end.inner()) else {
            return Err(invalid("the position is uncertain"));
        };
        let accession = genomic.accession.to_string();
        let chromosome = self
            .chromosomes
            .iter()
            .find(|(candidate, _)| *candidate == accession)
            .map(|(_, chromosome)| *chromosome)
            .ok_or_else(|| {
                Error::ValueError(format!(
                    "Contig {accession} has no RefSeq accession on this reference."
                ))
            })?;
        Ok(GenomicSpan {
            contig: format!("chr{chromosome}"),
            start: start.base.min(end.base),
            end: start.base.max(end.base),
        })
    }
}

const GRCH38_CHROMOSOMES: &[(&str, &str)] = &[
    ("NC_000001.11", "1"),
    ("NC_000002.12", "2"),
    ("NC_000003.12", "3"),
    ("NC_000004.12", "4"),
    ("NC_000005.10", "5"),
    ("NC_000006.12", "6"),
    ("NC_000007.14", "7"),
    ("NC_000008.11", "8"),
    ("NC_000009.12", "9"),
    ("NC_000010.11", "10"),
    ("NC_000011.10", "11"),
    ("NC_000012.12", "12"),
    ("NC_000013.11", "13"),
    ("NC_000014.9", "14"),
    ("NC_000015.10", "15"),
    ("NC_000016.10", "16"),
    ("NC_000017.11", "17"),
    ("NC_000018.10", "18"),
    ("NC_000019.10", "19"),
    ("NC_000020.11", "20"),
    ("NC_000021.9", "21"),
    ("NC_000022.11", "22"),
    ("NC_000023.11", "X"),
    ("NC_000024.10", "Y"),
    ("NC_012920.1", "M"),
];

const GRCH37_CHROMOSOMES: &[(&str, &str)] = &[
    ("NC_000001.10", "1"),
    ("NC_000002.11", "2"),
    ("NC_000003.11", "3"),
    ("NC_000004.11", "4"),
    ("NC_000005.9", "5"),
    ("NC_000006.11", "6"),
    ("NC_000007.13", "7"),
    ("NC_000008.10", "8"),
    ("NC_000009.11", "9"),
    ("NC_000010.10", "10"),
    ("NC_000011.9", "11"),
    ("NC_000012.11", "12"),
    ("NC_000013.10", "13"),
    ("NC_000014.8", "14"),
    ("NC_000015.9", "15"),
    ("NC_000016.9", "16"),
    ("NC_000017.10", "17"),
    ("NC_000018.9", "18"),
    ("NC_000019.9", "19"),
    ("NC_000020.10", "20"),
    ("NC_000021.8", "21"),
    ("NC_000022.10", "22"),
    ("NC_000023.10", "X"),
    ("NC_000024.9", "Y"),
];
