use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferro_hgvs::data::projection::Projector;
use ferro_hgvs::hgvs::location::GenomePos;
use ferro_hgvs::hgvs::{GenomeInterval, NaEdit};
use ferro_hgvs::liftover::ContigAliases;
use ferro_hgvs::prepare::{PrepareConfig, prepare_references};
use ferro_hgvs::reference::ReferenceProvider;
use ferro_hgvs::reference::multi_fasta::MultiFastaProvider;
use ferro_hgvs::reference::transcript::GenomeBuild;
use ferro_hgvs::vcf::{VcfRecord, vcf_to_genomic_hgvs};
use ferro_hgvs::{FerroError, HgvsVariant, VariantProjector, parse_hgvs};

use crate::reference::Reference;

const RCRS_ACCESSION: &str = "NC_012920.1";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HgvsError {
    #[error("HGVS failed: {0}")]
    Ferro(#[from] FerroError),

    #[error("HGVS is only available for hg38 and hg19, not {0}.")]
    UnsupportedReference(Reference),

    #[error("HGVS data for {reference} is not prepared in {}. Run `tgv download {reference}` to enable HGVS.", dir.display())]
    NotPrepared { reference: Reference, dir: PathBuf },

    #[error("HGVS is unavailable: {} has no transcript models. Run `tgv download {reference}` again.", dir.display())]
    MissingTranscriptModels { reference: Reference, dir: PathBuf },

    #[error("HGVS doesn't describe symbolic alleles")]
    SymbolicAllele,

    #[error("HGVS: {contig} has no RefSeq accession")]
    UnmappedContig { contig: String },

    #[error("HGVS: {accession} is not a chromosome on this reference")]
    UnmappedAccession { accession: String },

    #[error("HGVS failed: ALT is the same as REF")]
    IdenticalAlleles,

    #[error("HGVS failed: the HGVS library panicked")]
    Panicked,

    #[error("Invalid HGVS search {expression}: {reason}")]
    InvalidSearch {
        expression: String,
        reason: &'static str,
    },
}

fn genome_build(reference: &Reference) -> Result<GenomeBuild, HgvsError> {
    match reference {
        Reference::Hg38 => Ok(GenomeBuild::GRCh38),
        Reference::Hg19 => Ok(GenomeBuild::GRCh37),
        _ => Err(HgvsError::UnsupportedReference(reference.clone())),
    }
}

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

pub fn prepare(reference: &Reference, cache_dir: &str) -> Result<(), HgvsError> {
    let grch38 = genome_build(reference)? == GenomeBuild::GRCh38;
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
    Failed(HgvsError),
}

impl HgvsStatus {
    pub fn probe(reference: &Reference, cache_dir: &str) -> Self {
        if genome_build(reference).is_err() {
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
                HgvsError::UnsupportedReference(reference.clone()).to_string(),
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
    build: GenomeBuild,
    aliases: ContigAliases,
    provider: Arc<MultiFastaProvider>,
    projector: VariantProjector<Arc<MultiFastaProvider>>,
}

impl Engine {
    pub fn load(reference: &Reference, cache_dir: &str) -> Result<Self, HgvsError> {
        let build = genome_build(reference)?;
        let dir = data_dir(reference, cache_dir);
        let manifest = dir.join("manifest.json");
        if !manifest.is_file() {
            return Err(HgvsError::NotPrepared {
                reference: reference.clone(),
                dir,
            });
        }
        let provider = Arc::new(MultiFastaProvider::from_manifest(manifest)?);
        let cdot =
            provider
                .cdot_mapper()
                .cloned()
                .ok_or_else(|| HgvsError::MissingTranscriptModels {
                    reference: reference.clone(),
                    dir,
                })?;
        Ok(Self {
            build,
            aliases: ContigAliases::default_human(),
            projector: VariantProjector::new(Projector::new(cdot), provider.clone()),
            provider,
        })
    }

    fn refseq(&self, contig: &str) -> Option<&str> {
        self.aliases
            .resolve_to_refseq(contig, self.build)
            .filter(|accession| {
                !(self.build == GenomeBuild::GRCh37 && *accession == RCRS_ACCESSION)
            })
    }

    pub fn annotate(
        &self,
        contig: &str,
        start: u64,
        reference: &str,
        alternate: &str,
        preferred: &HashSet<String>,
    ) -> Result<VariantHgvs, HgvsError> {
        if alternate.is_empty()
            || alternate.starts_with('<')
            || alternate.contains(['[', ']', '*', '.'])
        {
            return Err(HgvsError::SymbolicAllele);
        }
        if reference.eq_ignore_ascii_case(alternate) {
            return Err(HgvsError::IdenticalAlleles);
        }
        let accession = self
            .refseq(contig)
            .ok_or_else(|| HgvsError::UnmappedContig {
                contig: contig.to_string(),
            })?;
        let reference = reference.to_ascii_uppercase();
        let record = VcfRecord::new(
            accession.to_string(),
            start,
            reference.clone(),
            vec![alternate.to_ascii_uppercase()],
        )
        .with_genome_build(self.build);
        let mut genomic = vcf_to_genomic_hgvs(&record, 0)?;
        if let (Some(NaEdit::Insertion { .. }), Some(after)) = (
            genomic.loc_edit.edit.inner(),
            genomic
                .loc_edit
                .location
                .start
                .inner()
                .map(|position| position.base)
                .filter(|base| *base > 1),
        ) {
            genomic.loc_edit.location =
                GenomeInterval::new(GenomePos::new(after - 1), GenomePos::new(after));
        }
        let variant = HgvsVariant::Genome(genomic);
        let reference_mismatch = self
            .provider
            .get_genomic_sequence(accession, start - 1, start - 1 + reference.len() as u64)
            .ok()
            .map(|genome| genome.to_ascii_uppercase())
            .filter(|genome| *genome != reference);
        let (normalized, projections) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Ok::<_, FerroError>((
                    self.projector.project_to_genomic_normalized(&variant)?,
                    self.projector.project_variant_all(&variant)?,
                ))
            }))
            .map_err(|_| HgvsError::Panicked)??;
        let normalized = normalized.to_string();
        let (genomic_accession, genomic) = split(&normalized)
            .map(|(accession, genomic)| (accession.to_string(), genomic.to_string()))
            .unwrap_or_else(|| (accession.to_string(), normalized.clone()));
        let base = |accession: &str| accession.split('.').next().unwrap_or(accession).to_string();
        let mut transcripts = projections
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

    pub fn locate(&self, accession: &str, description: &str) -> Result<GenomicSpan, HgvsError> {
        let invalid = |reason: &'static str| HgvsError::InvalidSearch {
            expression: format!("{accession}:{description}"),
            reason,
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
            None if self.refseq(accession) == Some(accession) => {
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
        let contig = self
            .refseq(&accession)
            .and_then(|accession| self.aliases.refseq_to_ucsc(accession))
            .ok_or_else(|| HgvsError::UnmappedAccession {
                accession: accession.clone(),
            })?;
        Ok(GenomicSpan {
            contig: contig.to_string(),
            start: start.base.min(end.base),
            end: start.base.max(end.base),
        })
    }
}
