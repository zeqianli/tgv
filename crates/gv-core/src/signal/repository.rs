use super::signal::{SignalBuilder, SignalColumns, SignalSchema, SignalTable};
use crate::{
    alignment::is_url,
    error::Error,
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
};

const BEDGRAPH_BIN_BASE: u64 = 4;

fn bedgraph_bases_per_row(bases_per_column: u64) -> u64 {
    let mut bases_per_row = 1;
    while bases_per_row * BEDGRAPH_BIN_BASE <= bases_per_column {
        bases_per_row *= BEDGRAPH_BIN_BASE;
    }
    bases_per_row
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
        let lines: Box<dyn BufRead> = if path.to_lowercase().ends_with(".gz") {
            Box::new(BufReader::new(bgzf::io::Reader::new(file)))
        } else {
            Box::new(BufReader::new(file))
        };
        let mut contigs: Vec<String> = Vec::new();
        let mut columns: HashMap<String, SignalColumns> = HashMap::new();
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
                columns.insert(contig.to_owned(), SignalColumns::default());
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

    fn read_signal(
        &self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<SignalTable, Error> {
        let contig_index = region.contig_index();
        let mut builder = SignalBuilder::new(bases_per_row);
        let Some(frame) = self.frames.get(contig_name) else {
            return builder.into_table(contig_index, (1, u64::MAX));
        };
        if let SignalBuilder::Raw(_) = builder {
            let mut data = frame.clone();
            data.with_column(Column::new(
                SignalSchema::CONTIG_INDEX.into(),
                vec![contig_index as u64; data.height()],
            ))?;
            return Ok(SignalTable::from_frame(
                data,
                contig_index,
                (1, u64::MAX),
                1,
            ));
        }
        let starts = frame.column(SignalSchema::START)?.u64()?;
        let ends = frame.column(SignalSchema::END)?.u64()?;
        let values = frame.column(SignalSchema::MEAN)?.f64()?;
        for ((start, end), value) in starts
            .into_no_null_iter()
            .zip(ends.into_no_null_iter())
            .zip(values.into_no_null_iter())
        {
            builder.push(start, end, value);
        }
        builder.into_table(contig_index, (1, u64::MAX))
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

    fn read_signal(
        &mut self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<SignalTable, Error> {
        let contig_index = region.contig_index();
        let mut builder = SignalBuilder::new(bases_per_row);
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

    fn read_signal(
        &mut self,
        region: &Region,
        contig_name: &str,
        bases_per_row: u64,
    ) -> Result<SignalTable, Error> {
        let contig_index = region.contig_index();
        let mut columns = SignalColumns::default();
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

pub enum SignalRepositoryEnum {
    BigWig(BigWig),
    PlainBedGraph(PlainBedGraph),
    IndexedBedGraph(IndexedBedGraph),
}

impl SignalRepositoryEnum {
    pub fn new(path: &str) -> Result<Self, Error> {
        let lower = path.to_lowercase();
        if is_url(path) {
            return Err(Error::UnsupportedRemoteFormat {
                url: path.to_owned(),
                format: if lower.ends_with(".bw") || lower.ends_with(".bigwig") {
                    "bigWig"
                } else {
                    "bedGraph"
                },
            });
        }
        if lower.ends_with(".bw") || lower.ends_with(".bigwig") {
            return Ok(Self::BigWig(BigWig::open(path)?));
        }
        if lower.ends_with(".gz")
            && let Some(index) = read_local_tabix_or_csi_index(path)?
        {
            return Ok(Self::IndexedBedGraph(IndexedBedGraph::open(path, index)?));
        }
        Ok(Self::PlainBedGraph(PlainBedGraph::open(path)?))
    }

    pub fn path(&self) -> &str {
        match self {
            Self::BigWig(file) => &file.path,
            Self::PlainBedGraph(file) => &file.path,
            Self::IndexedBedGraph(file) => &file.path,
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
        }
    }

    pub fn bases_per_row(&self, bases_per_column: u64) -> u64 {
        match self {
            Self::BigWig(file) => file.bases_per_row(bases_per_column),
            Self::PlainBedGraph(_) | Self::IndexedBedGraph(_) => {
                bedgraph_bases_per_row(bases_per_column)
            }
        }
    }

    pub fn read_signal(
        &mut self,
        region: &Region,
        contig_name: Option<&str>,
        bases_per_column: u64,
    ) -> Result<SignalTable, Error> {
        let bases_per_row = self.bases_per_row(bases_per_column);
        let Some(name) = contig_name else {
            return SignalColumns::default().into_table(
                region.contig_index(),
                (1, u64::MAX),
                bases_per_row,
            );
        };
        match self {
            Self::BigWig(file) => file.read_signal(region, name, bases_per_row),
            Self::PlainBedGraph(file) => file.read_signal(region, name, bases_per_row),
            Self::IndexedBedGraph(file) => file.read_signal(region, name, bases_per_row),
        }
    }
}
