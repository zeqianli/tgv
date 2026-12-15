use crate::format_macros::formats;

formats! {
    Bam("BAM", Alignment, [".bam"]) {
        index: Required([".bai"]),
        remote: S3,
    }
    Cram("CRAM", Alignment, [".cram"]) {
        index: Required([".crai"]),
        description: "tgv decodes CRAM records with its own reference.",
    }
    Vcf("VCF", Variant, [".vcf"]) {
        remote: S3,
    }
    BgzippedVcf("VCF (bgzipped)", Variant, [".vcf.gz", ".vcf.bgz"]) {
        index: Optional([".tbi", ".csi"]),
        remote: S3,
        description: "Ensure that large files are indexed to avoid slow down.",
    }
    Bcf("BCF", Variant, [".bcf"]) {
        index: Required([".csi"]),
        remote: S3,
        description: "Ensure that large files are indexed to avoid slow down.",
    }
    Bed("BED", Feature, [".bed"]) {
        remote: S3,
        edit: WholeFile,
    }
    BgzippedBed("BED (bgzipped)", Feature, [".bed.gz"]) {
        index: Optional([".tbi", ".csi"]),
        remote: S3,
        edit: WholeFile,
        description: "Ensure that large files are indexed to avoid slow down.",
    }
    BigBed("bigBed", Feature, [".bb", ".bigbed"]) {
        index: BuiltIn,
    }
    BigWig("bigWig", Continuous, [".bw", ".bigwig"]) {
        index: BuiltIn,
    }
    BedGraph("bedGraph", Continuous, [".bedgraph", ".bdg", ".bg"]) {}
    BgzippedBedGraph("bedGraph (bgzipped)", Continuous, [".bedgraph.gz"]) {
        index: Optional([".tbi", ".csi"]),
    }
    Wiggle("wiggle", Continuous, [".wig", ".wiggle"]) {}
    Fasta("FASTA", Reference, [".fa", ".fasta", ".fa.gz", ".fasta.gz", ".fna", ".fna.gz"]) {
        index: Required([".fai"]),
    }
    TwoBit("2bit", Reference, [".2bit"]) {
        index: BuiltIn,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormatCategory {
    Alignment,
    Variant,
    Feature,
    Continuous,
    Reference,
}

impl FormatCategory {
    pub const ALL: &'static [Self] = &[
        Self::Alignment,
        Self::Variant,
        Self::Feature,
        Self::Continuous,
        Self::Reference,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Alignment => "Alignments",
            Self::Variant => "Variants",
            Self::Feature => "BED",
            Self::Continuous => "Continuous",
            Self::Reference => "Reference",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexRequirement {
    None,
    BuiltIn,
    Required(&'static [&'static str]),
    Optional(&'static [&'static str]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteSupport {
    LocalOnly,
    S3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditSupport {
    ReadOnly,
    WholeFile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FormatSpec {
    pub format: FileFormat,
    pub name: &'static str,
    pub category: FormatCategory,
    pub extensions: &'static [&'static str],
    pub index: IndexRequirement,
    pub remote: RemoteSupport,
    pub edit: EditSupport,
    pub description: &'static str,
}

impl FileFormat {
    pub fn from_path(path: &str) -> Option<Self> {
        let lower = path.to_lowercase();
        let mut matched: Option<(Self, usize)> = None;
        for &format in Self::ALL {
            for &extension in format.spec().extensions {
                if lower.ends_with(extension)
                    && matched.is_none_or(|(_, len)| extension.len() > len)
                {
                    matched = Some((format, extension.len()));
                }
            }
        }
        matched.map(|(format, _)| format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;
    use std::collections::HashSet;

    #[rstest]
    #[case("reads.bam", Some(FileFormat::Bam))]
    #[case("s3://bucket/dir/READS.BAM", Some(FileFormat::Bam))]
    #[case("/data/reads.cram", Some(FileFormat::Cram))]
    #[case("calls.vcf", Some(FileFormat::Vcf))]
    #[case("calls.vcf.gz", Some(FileFormat::BgzippedVcf))]
    #[case("calls.VCF.BGZ", Some(FileFormat::BgzippedVcf))]
    #[case("calls.bcf", Some(FileFormat::Bcf))]
    #[case("peaks.bed", Some(FileFormat::Bed))]
    #[case("peaks.bed.gz", Some(FileFormat::BgzippedBed))]
    #[case("genes.bb", Some(FileFormat::BigBed))]
    #[case("genes.BigBed", Some(FileFormat::BigBed))]
    #[case("signal.bw", Some(FileFormat::BigWig))]
    #[case("signal.bigwig", Some(FileFormat::BigWig))]
    #[case("signal.bedgraph", Some(FileFormat::BedGraph))]
    #[case("signal.bdg", Some(FileFormat::BedGraph))]
    #[case("signal.bg", Some(FileFormat::BedGraph))]
    #[case("signal.BedGraph.GZ", Some(FileFormat::BgzippedBedGraph))]
    #[case("signal.wig", Some(FileFormat::Wiggle))]
    #[case("signal.wiggle", Some(FileFormat::Wiggle))]
    #[case("genome.fa", Some(FileFormat::Fasta))]
    #[case("genome.fasta", Some(FileFormat::Fasta))]
    #[case("genome.fa.gz", Some(FileFormat::Fasta))]
    #[case("genome.fasta.gz", Some(FileFormat::Fasta))]
    #[case("genome.fna", Some(FileFormat::Fasta))]
    #[case("genome.fna.gz", Some(FileFormat::Fasta))]
    #[case("hg38.2bit", Some(FileFormat::TwoBit))]
    #[case("HG38.2BIT", Some(FileFormat::TwoBit))]
    #[case("notes.txt", None)]
    #[case("archive.gz", None)]
    #[case("reads.bam.bai", None)]
    #[case("calls.vcf.gz.tbi", None)]
    #[case("bam", None)]
    #[case("", None)]
    fn from_path_matches_expected_format(#[case] path: &str, #[case] expected: Option<FileFormat>) {
        assert_eq!(FileFormat::from_path(path), expected);
    }

    #[test]
    fn all_declared_extensions_are_unique_and_round_trip() {
        let mut seen = HashSet::new();
        for &format in FileFormat::ALL {
            let spec = format.spec();
            assert_eq!(spec.format, format);
            assert!(!spec.extensions.is_empty());
            for &ext in spec.extensions {
                assert!(ext.starts_with('.'));
                assert_eq!(ext, ext.to_ascii_lowercase());
                assert!(seen.insert(ext), "duplicate extension {ext}");
                assert_eq!(FileFormat::from_path(&format!("sample{ext}")), Some(format));
                assert_eq!(
                    FileFormat::from_path(&format!("SAMPLE{}", ext.to_ascii_uppercase())),
                    Some(format)
                );
            }
        }
    }
}
