use super::wig::{WigBuilder, WigColumns, WigSchema, WigTable};
use crate::{
    alignment::is_url,
    error::Error,
    formats::FileFormat,
    intervals::{Region, is_ucsc_data_line},
    object_storage::{index_contigs, read_local_tabix_or_csi_index},
};
use bigtools::{BigWigRead, utils::reopen::ReopenableFile};
use noodles::{bgzf, csi, csi::BinningIndex};
use polars::prelude::*;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    str::SplitWhitespace,
};

const WIG_BIN_BASE: u64 = 4;

fn wig_bases_per_row(bases_per_column: u64) -> u64 {
    let mut bases_per_row = 1;
    while bases_per_row * WIG_BIN_BASE <= bases_per_column {
        bases_per_row *= WIG_BIN_BASE;
    }
    bases_per_row
}

fn read_wig_from_frames(
    frames: &HashMap<String, DataFrame>,
    region: &Region,
    contig_name: &str,
    bases_per_row: u64,
) -> Result<WigTable, Error> {
    let contig_index = region.contig_index();
    let mut builder = WigBuilder::new(bases_per_row);
    let Some(frame) = frames.get(contig_name) else {
        return builder.into_table(contig_index, (1, u64::MAX));
    };
    if let WigBuilder::Raw(_) = builder {
        let mut data = frame.clone();
        data.with_column(Column::new(
            WigSchema::CONTIG_INDEX.into(),
            vec![contig_index as u64; data.height()],
        ))?;
        return Ok(WigTable::from_frame(data, contig_index, (1, u64::MAX), 1));
    }
    let starts = frame.column(WigSchema::START)?.u64()?;
    let ends = frame.column(WigSchema::END)?.u64()?;
    let values = frame.column(WigSchema::MEAN)?.f64()?;
    for ((start, end), value) in starts
        .into_no_null_iter()
        .zip(ends.into_no_null_iter())
        .zip(values.into_no_null_iter())
    {
        builder.push(start, end, value);
    }
    builder.into_table(contig_index, (1, u64::MAX))
}

fn parse_bedgraph_line(line: &str) -> Result<Option<(&str, u64, u64, f64)>, &'static str> {
    if !is_ucsc_data_line(line) {
        return Ok(None);
    }
    let mut fields = line.trim_end().split_whitespace();
    let (Some(contig), Some(start), Some(end), Some(value), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Err("expected four fields");
    };
    let start: u64 = start.parse().map_err(|_| "the start isn't an integer")?;
    let end: u64 = end.parse().map_err(|_| "the end isn't an integer")?;
    let value: f64 = value.parse().map_err(|_| "the value isn't a number")?;
    if !value.is_finite() {
        return Err("the value isn't finite");
    }
    if start >= end {
        return Err("the start isn't before the end");
    }
    Ok(Some((contig, start + 1, end, value)))
}

enum WigSection {
    VariableStep {
        chrom: String,
        span: u64,
    },
    FixedStep {
        chrom: String,
        next_start: Option<u64>,
        step: u64,
        span: u64,
    },
}

fn parse_positive_u64(value: &str, err: &'static str) -> Result<u64, &'static str> {
    let parsed: u64 = value.parse().map_err(|_| err)?;
    if parsed == 0 {
        return Err(err);
    }
    Ok(parsed)
}

fn parse_wig_declaration(
    kind: &str,
    params: SplitWhitespace<'_>,
) -> Result<WigSection, &'static str> {
    match kind {
        "variableStep" => {
            let mut chrom: Option<String> = None;
            let mut span: Option<u64> = None;
            for token in params {
                let Some((key, value)) = token.split_once('=') else {
                    return Err("expected key=value parameter");
                };
                match key {
                    "chrom" => {
                        if chrom.is_some() {
                            return Err("duplicate chrom parameter");
                        }
                        if value.is_empty() {
                            return Err("the chrom is empty");
                        }
                        chrom = Some(value.to_owned());
                    }
                    "span" => {
                        if span.is_some() {
                            return Err("duplicate span parameter");
                        }
                        span = Some(parse_positive_u64(
                            value,
                            "the span isn't a positive integer",
                        )?);
                    }
                    _ => return Err("unknown variableStep parameter"),
                }
            }
            let Some(chrom) = chrom else {
                return Err("missing chrom parameter");
            };
            Ok(WigSection::VariableStep {
                chrom,
                span: span.unwrap_or(1),
            })
        }
        "fixedStep" => {
            let mut chrom: Option<String> = None;
            let mut start: Option<u64> = None;
            let mut step: Option<u64> = None;
            let mut span: Option<u64> = None;
            for token in params {
                let Some((key, value)) = token.split_once('=') else {
                    return Err("expected key=value parameter");
                };
                match key {
                    "chrom" => {
                        if chrom.is_some() {
                            return Err("duplicate chrom parameter");
                        }
                        if value.is_empty() {
                            return Err("the chrom is empty");
                        }
                        chrom = Some(value.to_owned());
                    }
                    "start" => {
                        if start.is_some() {
                            return Err("duplicate start parameter");
                        }
                        start = Some(parse_positive_u64(
                            value,
                            "the start isn't a positive integer",
                        )?);
                    }
                    "step" => {
                        if step.is_some() {
                            return Err("duplicate step parameter");
                        }
                        step = Some(parse_positive_u64(
                            value,
                            "the step isn't a positive integer",
                        )?);
                    }
                    "span" => {
                        if span.is_some() {
                            return Err("duplicate span parameter");
                        }
                        span = Some(parse_positive_u64(
                            value,
                            "the span isn't a positive integer",
                        )?);
                    }
                    _ => return Err("unknown fixedStep parameter"),
                }
            }
            let Some(chrom) = chrom else {
                return Err("missing chrom parameter");
            };
            let Some(start) = start else {
                return Err("missing start parameter");
            };
            Ok(WigSection::FixedStep {
                chrom,
                next_start: Some(start),
                step: step.unwrap_or(1),
                span: span.unwrap_or(1),
            })
        }
        _ => unreachable!(),
    }
}

pub struct PlainWig {
    path: String,
    contigs: Vec<String>,
    frames: HashMap<String, DataFrame>,
}

impl PlainWig {
    fn open(path: &str) -> Result<Self, Error> {
        let failed = |operation| {
            move |source| Error::FileOperationError {
                operation,
                path: path.into(),
                source,
            }
        };
        let file = File::open(path).map_err(failed("open the wiggle"))?;
        let mut contigs: Vec<String> = Vec::new();
        let mut columns: HashMap<String, WigColumns> = HashMap::new();
        let mut section: Option<WigSection> = None;
        for line in BufReader::new(file).lines() {
            let line = line.map_err(failed("read the wiggle"))?;
            let invalid = |reason| Error::InvalidWigLine {
                path: path.to_owned(),
                line: line.clone(),
                reason,
            };
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut fields = trimmed.split_whitespace();
            let first = fields.next().expect("non-empty trimmed line");
            match first {
                "browser" => continue,
                "track" => {
                    section = None;
                    continue;
                }
                "variableStep" | "fixedStep" => {
                    section = Some(parse_wig_declaration(first, fields).map_err(invalid)?);
                    continue;
                }
                _ => {}
            }
            let (chrom, start, end, value) = match section.as_mut() {
                None => {
                    return Err(invalid(
                        "data line before a variableStep or fixedStep declaration",
                    ));
                }
                Some(WigSection::VariableStep { chrom, span }) => {
                    let (Some(value_str), None) = (fields.next(), fields.next()) else {
                        return Err(invalid("expected two fields for variableStep"));
                    };
                    let start = parse_positive_u64(first, "the start isn't a positive integer")
                        .map_err(invalid)?;
                    let value: f64 = value_str
                        .parse()
                        .map_err(|_| invalid("the value isn't a number"))?;
                    if !value.is_finite() {
                        return Err(invalid("the value isn't finite"));
                    }
                    let end = start
                        .checked_add(*span - 1)
                        .ok_or_else(|| invalid("the interval overflows"))?;
                    (chrom.as_str(), start, end, value)
                }
                Some(WigSection::FixedStep {
                    chrom,
                    next_start,
                    step,
                    span,
                }) => {
                    if fields.next().is_some() {
                        return Err(invalid("expected one value for fixedStep"));
                    }
                    let value: f64 = first
                        .parse()
                        .map_err(|_| invalid("the value isn't a number"))?;
                    if !value.is_finite() {
                        return Err(invalid("the value isn't finite"));
                    }
                    let start = next_start.ok_or_else(|| invalid("the interval overflows"))?;
                    let end = start
                        .checked_add(*span - 1)
                        .ok_or_else(|| invalid("the interval overflows"))?;
                    *next_start = start.checked_add(*step);
                    (chrom.as_str(), start, end, value)
                }
            };
            if !columns.contains_key(chrom) {
                contigs.push(chrom.to_owned());
                columns.insert(chrom.to_owned(), WigColumns::default());
            }
            columns
                .get_mut(chrom)
                .expect("inserted above")
                .push_value(start, end, value);
        }
        let frames = columns
            .into_iter()
            .map(|(contig, columns)| Ok((contig, columns.into_frame(0)?)))
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            path: path.to_owned(),
            contigs,
            frames,
        })
    }

    fn read_wig(
        &self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<WigTable, Error> {
        read_wig_from_frames(&self.frames, region, contig_name, bases_per_row)
    }
}

pub struct PlainBedGraph {
    path: String,
    contigs: Vec<String>,
    frames: HashMap<String, DataFrame>,
}

impl PlainBedGraph {
    fn open(path: &str) -> Result<Self, Error> {
        let failed = |operation| {
            move |source| Error::FileOperationError {
                operation,
                path: path.into(),
                source,
            }
        };
        let file = File::open(path).map_err(failed("open the bedGraph"))?;
        let lines: Box<dyn BufRead> =
            if FileFormat::from_path(path) == Some(FileFormat::BgzippedBedGraph) {
                Box::new(BufReader::new(bgzf::io::Reader::new(file)))
            } else {
                Box::new(BufReader::new(file))
            };
        let mut contigs: Vec<String> = Vec::new();
        let mut columns: HashMap<String, WigColumns> = HashMap::new();
        for line in lines.lines() {
            let line = line.map_err(failed("read the bedGraph"))?;
            let Some((contig, start, end, value)) =
                parse_bedgraph_line(&line).map_err(|reason| Error::InvalidBedGraphLine {
                    path: path.to_owned(),
                    line: line.clone(),
                    reason,
                })?
            else {
                continue;
            };
            if !columns.contains_key(contig) {
                contigs.push(contig.to_owned());
                columns.insert(contig.to_owned(), WigColumns::default());
            }
            columns
                .get_mut(contig)
                .expect("inserted above")
                .push_value(start, end, value);
        }
        let frames = columns
            .into_iter()
            .map(|(contig, columns)| Ok((contig, columns.into_frame(0)?)))
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            path: path.to_owned(),
            contigs,
            frames,
        })
    }

    fn read_wig(
        &self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<WigTable, Error> {
        read_wig_from_frames(&self.frames, region, contig_name, bases_per_row)
    }
}

pub struct IndexedBedGraph {
    path: String,
    reader: csi::io::IndexedReader<bgzf::io::Reader<File>, Box<dyn BinningIndex>>,
    contigs: Vec<String>,
}

impl IndexedBedGraph {
    fn open(path: &str, index: Box<dyn BinningIndex>) -> Result<Self, Error> {
        let contigs = index_contigs(&index);
        let file = File::open(path).map_err(|source| Error::FileOperationError {
            operation: "open the bedGraph",
            path: path.into(),
            source,
        })?;
        Ok(Self {
            path: path.to_owned(),
            reader: csi::io::IndexedReader::new(file, index),
            contigs,
        })
    }

    fn read_wig(
        &mut self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<WigTable, Error> {
        let contig_index = region.contig_index();
        let mut builder = WigBuilder::new(bases_per_row);
        if !self.contigs.iter().any(|contig| contig == contig_name) {
            return builder.into_table(contig_index, (1, u64::MAX));
        }
        let (query_start, query_end) = if bases_per_row <= 1 {
            (region.start(), region.end())
        } else {
            let first_bin = (region.start() - 1) / bases_per_row;
            let last_bin = (region.end() - 1) / bases_per_row;
            let aligned_start = first_bin * bases_per_row + 1;
            let aligned_end = last_bin
                .saturating_add(1)
                .saturating_mul(bases_per_row)
                .min(usize::MAX as u64);
            (aligned_start, aligned_end)
        };
        let noodles_region = noodles::core::Region::new(
            contig_name,
            noodles::core::Position::try_from(query_start as usize)?
                ..=noodles::core::Position::try_from(query_end as usize)?,
        );
        for record in self.reader.query(&noodles_region)? {
            let record = record.map_err(|source| Error::FileOperationError {
                operation: "query the bedGraph",
                path: self.path.clone().into(),
                source,
            })?;
            let line = record.as_ref();
            if let Some((_, start, end, value)) =
                parse_bedgraph_line(line).map_err(|reason| Error::InvalidBedGraphLine {
                    path: self.path.clone(),
                    line: line.to_owned(),
                    reason,
                })?
            {
                if bases_per_row <= 1 {
                    builder.push(start, end, value);
                } else {
                    let clipped_start = start.max(query_start);
                    let clipped_end = end.min(query_end);
                    if clipped_start <= clipped_end {
                        builder.push(clipped_start, clipped_end, value);
                    }
                }
            }
        }
        builder.into_table(contig_index, (query_start, query_end))
    }
}

pub struct BigWig {
    path: String,
    reader: BigWigRead<ReopenableFile>,
    reduction_levels: Vec<u64>,
}

impl BigWig {
    fn open(path: &str) -> Result<Self, Error> {
        let reader = BigWigRead::open_file(path).map_err(|source| Error::BigWigOpen {
            path: path.to_owned(),
            source,
        })?;
        let mut reduction_levels: Vec<u64> = reader
            .info()
            .zoom_headers
            .iter()
            .map(|header| u64::from(header.reduction_level))
            .filter(|&level| level > 1)
            .collect();
        reduction_levels.sort_unstable();
        reduction_levels.dedup();
        Ok(Self {
            path: path.to_owned(),
            reader,
            reduction_levels,
        })
    }

    fn bases_per_row(&self, bases_per_column: u64) -> u64 {
        self.reduction_levels
            .iter()
            .copied()
            .filter(|&level| level <= bases_per_column)
            .max()
            .unwrap_or(1)
    }

    fn read_wig(
        &mut self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<WigTable, Error> {
        let contig_index = region.contig_index();
        let mut columns = WigColumns::default();
        if !self
            .reader
            .chroms()
            .iter()
            .any(|chrom| chrom.name == contig_name)
        {
            return columns.into_table(contig_index, (1, u64::MAX), bases_per_row);
        }
        let (start, end) = region.to_zero_based_u32_bounds();
        let read_error = |source| Error::BigWigRead {
            path: self.path.clone(),
            source,
        };
        if bases_per_row == 1 {
            for value in self
                .reader
                .get_interval(contig_name, start, end)
                .map_err(read_error)?
            {
                let value = value.map_err(read_error)?;
                if region.overlaps_zero_based(value.start, value.end) {
                    columns.push_value(
                        u64::from(value.start) + 1,
                        u64::from(value.end),
                        f64::from(value.value),
                    );
                }
            }
        } else {
            let records = self
                .reader
                .get_zoom_interval(contig_name, start, end, bases_per_row as u32)
                .map_err(|source| Error::BigWigZoom {
                    path: self.path.clone(),
                    reduction_level: bases_per_row,
                    source,
                })?;
            for record in records {
                let record = record.map_err(read_error)?;
                let summary = record.summary;
                if summary.bases_covered > 0 && region.overlaps_zero_based(record.start, record.end)
                {
                    columns.push_summary(
                        u64::from(record.start) + 1,
                        u64::from(record.end),
                        summary.sum / summary.bases_covered as f64,
                        summary.min_val,
                        summary.max_val,
                    );
                }
            }
        }
        columns.into_table(contig_index, (region.start(), region.end()), bases_per_row)
    }
}

pub enum WigRepositoryEnum {
    BigWig(BigWig),
    PlainBedGraph(PlainBedGraph),
    IndexedBedGraph(IndexedBedGraph),
    PlainWig(PlainWig),
}

impl WigRepositoryEnum {
    pub fn new(path: &str) -> Result<Self, Error> {
        let format = FileFormat::from_path(path);
        if is_url(path) {
            return Err(Error::UnsupportedRemoteFormat {
                url: path.to_owned(),
                format: format
                    .map(|format| format.spec().name)
                    .unwrap_or(FileFormat::BedGraph.spec().name),
            });
        }
        match format {
            Some(FileFormat::BigWig) => Ok(Self::BigWig(BigWig::open(path)?)),
            Some(FileFormat::Wiggle) => Ok(Self::PlainWig(PlainWig::open(path)?)),
            Some(FileFormat::BgzippedBedGraph) => {
                if let Some(index) = read_local_tabix_or_csi_index(path)? {
                    Ok(Self::IndexedBedGraph(IndexedBedGraph::open(path, index)?))
                } else {
                    Ok(Self::PlainBedGraph(PlainBedGraph::open(path)?))
                }
            }
            _ => Ok(Self::PlainBedGraph(PlainBedGraph::open(path)?)),
        }
    }

    pub fn path(&self) -> &str {
        match self {
            Self::BigWig(file) => &file.path,
            Self::PlainBedGraph(file) => &file.path,
            Self::IndexedBedGraph(file) => &file.path,
            Self::PlainWig(file) => &file.path,
        }
    }

    pub fn read_contigs(&self) -> Vec<(String, Option<u64>)> {
        match self {
            Self::BigWig(file) => file
                .reader
                .chroms()
                .iter()
                .map(|chrom| (chrom.name.clone(), Some(u64::from(chrom.length))))
                .collect(),
            Self::PlainBedGraph(file) => file
                .contigs
                .iter()
                .map(|name| (name.clone(), None))
                .collect(),
            Self::IndexedBedGraph(file) => file
                .contigs
                .iter()
                .map(|name| (name.clone(), None))
                .collect(),
            Self::PlainWig(file) => file
                .contigs
                .iter()
                .map(|name| (name.clone(), None))
                .collect(),
        }
    }

    pub fn bases_per_row(&self, bases_per_column: u64) -> u64 {
        match self {
            Self::BigWig(file) => file.bases_per_row(bases_per_column),
            Self::PlainBedGraph(_) | Self::IndexedBedGraph(_) | Self::PlainWig(_) => {
                wig_bases_per_row(bases_per_column)
            }
        }
    }

    pub fn read_wig(
        &mut self,
        region: &Region,
        contig_name: Option<&str>,
        bases_per_column: u64,
    ) -> Result<WigTable, Error> {
        let bases_per_row = self.bases_per_row(bases_per_column);
        let Some(name) = contig_name else {
            return WigColumns::default().into_table(
                region.contig_index(),
                (1, u64::MAX),
                bases_per_row,
            );
        };
        match self {
            Self::BigWig(file) => file.read_wig(region, name, bases_per_row),
            Self::PlainBedGraph(file) => file.read_wig(region, name, bases_per_row),
            Self::IndexedBedGraph(file) => file.read_wig(region, name, bases_per_row),
            Self::PlainWig(file) => file.read_wig(region, name, bases_per_row),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        intervals::{Focus, IntervalTable},
        settings::{FilePath, classify_and_build_tracks},
    };
    use rstest::rstest;
    use tempfile::TempDir;

    fn write_wig(dir: &TempDir, name: &str, contents: &str) -> String {
        let path = dir.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn region(contig_index: usize, start: u64, end: u64) -> Region {
        Region {
            focus: Focus {
                contig_index,
                position: (start + end) / 2,
            },
            half_width: (end - start).div_ceil(2),
        }
    }

    fn rows_from_table(table: &WigTable) -> Vec<(u64, u64, f64, f64, f64)> {
        let starts = table.data.column(WigSchema::START).unwrap().u64().unwrap();
        let ends = table.data.column(WigSchema::END).unwrap().u64().unwrap();
        let means = table.data.column(WigSchema::MEAN).unwrap().f64().unwrap();
        let mins = table.data.column(WigSchema::MIN).unwrap().f64().unwrap();
        let maxes = table.data.column(WigSchema::MAX).unwrap().f64().unwrap();
        starts
            .into_no_null_iter()
            .zip(ends.into_no_null_iter())
            .zip(means.into_no_null_iter())
            .zip(mins.into_no_null_iter())
            .zip(maxes.into_no_null_iter())
            .map(|((((start, end), mean), min), max)| (start, end, mean, min, max))
            .collect()
    }

    #[rstest]
    #[case::variable_step_default_span(
        "test.wig",
        "variableStep chrom=chr2\n300701 12.5\n300702 -4.0\n",
        "chr2",
        vec![(300_701, 300_701, 12.5), (300_702, 300_702, -4.0)]
    )]
    #[case::variable_step_with_span(
        "test.wig",
        "variableStep chrom=chr2 span=5\n300701\t12.5\n",
        "chr2",
        vec![(300_701, 300_705, 12.5)]
    )]
    #[case::fixed_step_defaults(
        "test.wig",
        "fixedStep chrom=chr3 start=10\n1.5\n-2.5\n",
        "chr3",
        vec![(10, 10, 1.5), (11, 11, -2.5)]
    )]
    #[case::fixed_step_with_step_and_span(
        "test.wig",
        "fixedStep chrom=chr3 start=400601 step=100 span=5\n11\n22\n33\n",
        "chr3",
        vec![
            (400_601, 400_605, 11.0),
            (400_701, 400_705, 22.0),
            (400_801, 400_805, 33.0),
        ]
    )]
    #[case::ucsc_headers_and_mixed_sections(
        "mixed.wiggle",
        concat!(
            "browser position chr19:100-500\r\n",
            "# comment line\r\n",
            "track type=wiggle_0 name=\"mixed\" visibility=full\r\n",
            "fixedStep chrom=chr19 start=300 step=50 span=10\r\n",
            "20\r\n",
            "30\r\n",
            "track type=wiggle_0 name=\"second\"\r\n",
            "variableStep chrom=chr19 span=5\r\n",
            "100 10.0\r\n",
        ),
        "chr19",
        vec![
            (100, 104, 10.0),
            (300, 309, 20.0),
            (350, 359, 30.0),
        ]
    )]
    fn reads_plain_wig(
        #[case] file_name: &str,
        #[case] contents: &str,
        #[case] contig: &str,
        #[case] expected: Vec<(u64, u64, f64)>,
    ) {
        let dir = TempDir::new().unwrap();
        let path = write_wig(&dir, file_name, contents);
        assert_eq!(
            classify_and_build_tracks(std::slice::from_ref(&path)).unwrap(),
            vec![FilePath::WigPath(path.clone())]
        );
        let mut repository = WigRepositoryEnum::new(&path).unwrap();
        assert!(matches!(repository, WigRepositoryEnum::PlainWig(_)));
        assert_eq!(repository.read_contigs(), vec![(contig.to_owned(), None)]);

        let viewed = region(2, 1, 1_000_000);
        let table = repository.read_wig(&viewed, Some(contig), 1).unwrap();
        assert_eq!(table.bases_per_row, 1);
        assert!(table.has_complete_data(&viewed, 1));
        assert_eq!(
            rows_from_table(&table),
            expected
                .into_iter()
                .map(|(start, end, value)| (start, end, value, value, value))
                .collect::<Vec<_>>()
        );
        let queried = table.query(2, 1, 1_000_000).unwrap();
        assert_eq!(queried.height(), table.data.height());
    }

    #[test]
    fn plain_wig_bins_when_zoomed_out_and_handles_missing_contig() {
        let dir = TempDir::new().unwrap();
        let path = write_wig(
            &dir,
            "binned.wig",
            "fixedStep chrom=chr1 start=1 step=1\n10\n20\n30\n40\n2\n6\n",
        );
        let mut repository = WigRepositoryEnum::new(&path).unwrap();
        let viewed = region(0, 1, 16);

        let table = repository.read_wig(&viewed, Some("chr1"), 4).unwrap();
        assert_eq!(table.bases_per_row, 4);
        assert_eq!(
            rows_from_table(&table),
            vec![(1, 4, 25.0, 10.0, 40.0), (5, 8, 4.0, 2.0, 6.0)]
        );

        let missing = repository.read_wig(&viewed, Some("chr2"), 1).unwrap();
        assert_eq!(missing.data.height(), 0);
    }

    #[test]
    fn rejects_remote_wig_url() {
        let error = WigRepositoryEnum::new("https://example.org/signal.wig")
            .err()
            .unwrap();
        assert!(matches!(
            error,
            Error::UnsupportedRemoteFormat {
                format: "wiggle",
                ..
            }
        ));
    }

    #[rstest]
    #[case::data_before_declaration(
        "100 1.5\n",
        "data line before a variableStep or fixedStep declaration"
    )]
    #[case::data_after_track_without_declaration(
        "variableStep chrom=chr1\n10 1.0\ntrack type=wiggle_0\n20 2.0\n",
        "data line before a variableStep or fixedStep declaration"
    )]
    #[case::missing_chrom("variableStep span=5\n", "missing chrom parameter")]
    #[case::empty_chrom("variableStep chrom=\n", "the chrom is empty")]
    #[case::duplicate_chrom("variableStep chrom=chr1 chrom=chr2\n", "duplicate chrom parameter")]
    #[case::unknown_variable_step_param(
        "variableStep chrom=chr1 step=2\n",
        "unknown variableStep parameter"
    )]
    #[case::malformed_param("variableStep chrom\n", "expected key=value parameter")]
    #[case::zero_span(
        "variableStep chrom=chr1 span=0\n",
        "the span isn't a positive integer"
    )]
    #[case::missing_fixed_start("fixedStep chrom=chr1 step=10\n", "missing start parameter")]
    #[case::zero_fixed_start(
        "fixedStep chrom=chr1 start=0 step=10\n",
        "the start isn't a positive integer"
    )]
    #[case::zero_fixed_step(
        "fixedStep chrom=chr1 start=1 step=0\n",
        "the step isn't a positive integer"
    )]
    #[case::unknown_fixed_step_param(
        "fixedStep chrom=chr1 start=1 foo=bar\n",
        "unknown fixedStep parameter"
    )]
    #[case::variable_step_zero_start(
        "variableStep chrom=chr1\n0 1.0\n",
        "the start isn't a positive integer"
    )]
    #[case::variable_step_wrong_field_count(
        "variableStep chrom=chr1\n10\n",
        "expected two fields for variableStep"
    )]
    #[case::fixed_step_extra_field(
        "fixedStep chrom=chr1 start=1\n1.0 2.0\n",
        "expected one value for fixedStep"
    )]
    #[case::non_numeric_value("fixedStep chrom=chr1 start=1\nabc\n", "the value isn't a number")]
    #[case::nan_value("fixedStep chrom=chr1 start=1\nNaN\n", "the value isn't finite")]
    #[case::inf_value("variableStep chrom=chr1\n10 inf\n", "the value isn't finite")]
    #[case::interval_overflow(
        "variableStep chrom=chr1 span=5\n18446744073709551615 1.0\n",
        "the interval overflows"
    )]
    fn rejects_invalid_wig_lines(#[case] contents: &str, #[case] expected_reason: &'static str) {
        let dir = TempDir::new().unwrap();
        let path = write_wig(&dir, "bad.wig", contents);
        let error = WigRepositoryEnum::new(&path).err().unwrap();
        assert!(
            matches!(error, Error::InvalidWigLine { reason, .. } if reason == expected_reason),
            "unexpected error: {error:?}"
        );
    }
}
