use crate::{
    error::Error,
    intervals::{IntervalSchema, IntervalTable, Region},
    table_schema::{ColumnDoc, TableSchema},
};
use polars::prelude::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct SignalTable {
    pub data: DataFrame,
    pub contig_index: usize,
    data_complete_left_bound: u64,
    data_complete_right_bound: u64,
    pub bases_per_row: u64,
}

pub struct SignalSchema;

impl SignalSchema {
    pub const CONTIG_INDEX: &'static str = IntervalSchema::CONTIG_INDEX;
    pub const START: &'static str = IntervalSchema::START;
    pub const END: &'static str = IntervalSchema::END;
    pub const MEAN: &'static str = "mean";
    pub const MIN: &'static str = "min";
    pub const MAX: &'static str = "max";
}

impl TableSchema for SignalSchema {
    fn schema() -> SchemaRef {
        let mut schema = Schema::with_capacity(6);
        schema.insert(Self::CONTIG_INDEX.into(), DataType::UInt64);
        schema.insert(Self::START.into(), DataType::UInt64);
        schema.insert(Self::END.into(), DataType::UInt64);
        schema.insert(Self::MEAN.into(), DataType::Float64);
        schema.insert(Self::MIN.into(), DataType::Float64);
        schema.insert(Self::MAX.into(), DataType::Float64);
        Arc::new(schema)
    }

    fn column_docs() -> &'static [ColumnDoc] {
        &[
            ColumnDoc {
                name: Self::START,
                description: "The 1-based first position, converted from the 0-based start in bigWig and bedGraph files.",
            },
            ColumnDoc {
                name: Self::END,
                description: "The last position, inclusive.",
            },
            ColumnDoc {
                name: Self::MEAN,
                description: "The mean value over the covered bases of the interval. Equal to `min` and `max` for raw values.",
            },
            ColumnDoc {
                name: Self::MIN,
                description: "The smallest value in the interval.",
            },
            ColumnDoc {
                name: Self::MAX,
                description: "The largest value in the interval.",
            },
        ]
    }
}

impl Default for SignalTable {
    fn default() -> Self {
        Self {
            data: SignalSchema::empty(),
            contig_index: 0,
            data_complete_left_bound: u64::MAX,
            data_complete_right_bound: 0,
            bases_per_row: 1,
        }
    }
}

impl IntervalTable for SignalTable {
    fn query(&self, contig_index: usize, start: u64, end: u64) -> Result<DataFrame, Error> {
        if start == 0 {
            return Err(Error::ValueError(
                "Interval queries require a positive start.".into(),
            ));
        }
        if start > end {
            return Ok(SignalSchema::empty());
        }
        Ok(self
            .data
            .clone()
            .lazy()
            .filter(
                col(SignalSchema::CONTIG_INDEX)
                    .eq(lit(contig_index as u64))
                    .and(col(SignalSchema::START).lt_eq(lit(end)))
                    .and(col(SignalSchema::END).gt_eq(lit(start))),
            )
            .collect()?)
    }
}

impl SignalTable {
    pub fn has_complete_data(&self, region: &Region, bases_per_row: u64) -> bool {
        region.contig_index() == self.contig_index
            && region.start() >= self.data_complete_left_bound
            && region.end() <= self.data_complete_right_bound
            && bases_per_row == self.bases_per_row
    }
}

#[derive(Default)]
pub(super) struct SignalColumns {
    pub starts: Vec<u64>,
    pub ends: Vec<u64>,
    pub means: Vec<f64>,
    pub mins: Vec<f64>,
    pub maxes: Vec<f64>,
}

impl SignalColumns {
    pub fn push_value(&mut self, start: u64, end: u64, value: f64) {
        self.push_summary(start, end, value, value, value);
    }

    pub fn push_summary(&mut self, start: u64, end: u64, mean: f64, min: f64, max: f64) {
        self.starts.push(start);
        self.ends.push(end);
        self.means.push(mean);
        self.mins.push(min);
        self.maxes.push(max);
    }

    pub fn into_frame(self, contig_index: usize) -> Result<DataFrame, Error> {
        let height = self.starts.len();
        Ok(DataFrame::new(
            height,
            vec![
                Column::new(
                    SignalSchema::CONTIG_INDEX.into(),
                    vec![contig_index as u64; height],
                ),
                Column::new(SignalSchema::START.into(), self.starts),
                Column::new(SignalSchema::END.into(), self.ends),
                Column::new(SignalSchema::MEAN.into(), self.means),
                Column::new(SignalSchema::MIN.into(), self.mins),
                Column::new(SignalSchema::MAX.into(), self.maxes),
            ],
        )?
        .sort([SignalSchema::START], SortMultipleOptions::default())?)
    }

    pub fn into_table(
        self,
        contig_index: usize,
        loaded_bounds: (u64, u64),
        bases_per_row: u64,
    ) -> Result<SignalTable, Error> {
        Ok(SignalTable::from_frame(
            self.into_frame(contig_index)?,
            contig_index,
            loaded_bounds,
            bases_per_row,
        ))
    }
}

impl SignalTable {
    pub(super) fn from_frame(
        data: DataFrame,
        contig_index: usize,
        loaded_bounds: (u64, u64),
        bases_per_row: u64,
    ) -> Self {
        Self {
            data,
            contig_index,
            data_complete_left_bound: loaded_bounds.0,
            data_complete_right_bound: loaded_bounds.1,
            bases_per_row,
        }
    }
}

pub(super) struct Bin {
    covered: u64,
    sum: f64,
    min: f64,
    max: f64,
}

pub(super) enum SignalBuilder {
    Raw(SignalColumns),
    Binned {
        bases_per_row: u64,
        bins: BTreeMap<u64, Bin>,
    },
}

impl SignalBuilder {
    pub fn new(bases_per_row: u64) -> Self {
        if bases_per_row <= 1 {
            Self::Raw(SignalColumns::default())
        } else {
            Self::Binned {
                bases_per_row,
                bins: BTreeMap::new(),
            }
        }
    }

    pub fn push(&mut self, start: u64, end: u64, value: f64) {
        match self {
            Self::Raw(columns) => columns.push_value(start, end, value),
            Self::Binned {
                bases_per_row,
                bins,
            } => {
                for bin in (start - 1) / *bases_per_row..=(end - 1) / *bases_per_row {
                    let bin_start = bin * *bases_per_row + 1;
                    let bin_end = bin_start + *bases_per_row - 1;
                    let covered = end.min(bin_end) - start.max(bin_start) + 1;
                    let entry = bins.entry(bin).or_insert(Bin {
                        covered: 0,
                        sum: 0.0,
                        min: value,
                        max: value,
                    });
                    entry.covered += covered;
                    entry.sum += value * covered as f64;
                    entry.min = entry.min.min(value);
                    entry.max = entry.max.max(value);
                }
            }
        }
    }

    pub fn into_table(
        self,
        contig_index: usize,
        loaded_bounds: (u64, u64),
    ) -> Result<SignalTable, Error> {
        match self {
            Self::Raw(columns) => columns.into_table(contig_index, loaded_bounds, 1),
            Self::Binned {
                bases_per_row,
                bins,
            } => {
                let mut columns = SignalColumns::default();
                for (bin, summary) in bins {
                    let start = bin * bases_per_row + 1;
                    columns.push_summary(
                        start,
                        start + bases_per_row - 1,
                        summary.sum / summary.covered as f64,
                        summary.min,
                        summary.max,
                    );
                }
                columns.into_table(contig_index, loaded_bounds, bases_per_row)
            }
        }
    }
}
