use crate::keys::{Key, KeyCode};
use crate::prepare::hover::variant_hgvs;
use gv_core::{
    bed::BedSchema, hgvs::HgvsStatus, intervals::IntervalTable, prelude::*, stacking::filter_rows,
    variant::VariantSchema,
};
use itertools::Itertools;
use noodles::sam::{self, alignment::RecordBuf, alignment::io::Write as _};
use polars::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPopup {
    pub title: String,
    pub rows: Vec<(String, String)>,
    pub scroll: usize,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PopupScroll {
    Lines(isize),
    HalfPages(isize),
    Pages(isize),
    Top,
    Bottom,
}

impl PopupScroll {
    pub fn from_key(key: Key) -> Option<Self> {
        Some(match (key.code, key.modifiers.control) {
            (KeyCode::Char('j') | KeyCode::Down, false) => Self::Lines(1),
            (KeyCode::Char('k') | KeyCode::Up, false) => Self::Lines(-1),
            (KeyCode::Char('d'), true) => Self::HalfPages(1),
            (KeyCode::Char('u'), true) => Self::HalfPages(-1),
            (KeyCode::Char('f'), true) | (KeyCode::Char(' ') | KeyCode::PageDown, false) => {
                Self::Pages(1)
            }
            (KeyCode::Char('b'), true) | (KeyCode::PageUp, false) => Self::Pages(-1),
            (KeyCode::Char('g') | KeyCode::Home, false) => Self::Top,
            (KeyCode::Char('G') | KeyCode::End, false) => Self::Bottom,
            _ => return None,
        })
    }
}

impl TextPopup {
    pub fn scroll_by(&mut self, scroll: PopupScroll, visible: usize, lines: usize) -> bool {
        let max = lines.saturating_sub(visible);
        let current = self.scroll.min(max);
        let page = visible.max(1) as isize;
        self.scroll = match scroll {
            PopupScroll::Lines(lines) => current.saturating_add_signed(lines),
            PopupScroll::HalfPages(pages) => {
                current.saturating_add_signed(pages * (page / 2).max(1))
            }
            PopupScroll::Pages(pages) => current.saturating_add_signed(pages * page),
            PopupScroll::Top => 0,
            PopupScroll::Bottom => max,
        }
        .min(max);
        self.scroll != current
    }

    const SAM_FIELDS: [&'static str; 11] = [
        "QNAME", "FLAG", "RNAME", "POS", "MAPQ", "CIGAR", "RNEXT", "PNEXT", "TLEN", "SEQ", "QUAL",
    ];

    pub fn read_details(header: &sam::Header, record: &RecordBuf) -> Result<Self, crate::Error> {
        let mut writer = sam::io::Writer::new(Vec::new());
        writer.write_alignment_record(header, record)?;
        let text = String::from_utf8(writer.into_inner())?;
        let mut fields = text.trim_end_matches('\n').split('\t');
        let mut rows: Vec<(String, String)> = Self::SAM_FIELDS
            .iter()
            .zip(fields.by_ref())
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        rows.extend(fields.map(|field| (String::new(), field.to_string())));
        Ok(Self {
            title: "Read details (Esc to close)".to_string(),
            rows,
            scroll: 0,
        })
    }
}

const MAX_FEATURES: usize = 5;

fn strings(list: &ListChunked, row: usize) -> Result<Vec<String>, crate::Error> {
    Ok(match list.get_as_series(row) {
        Some(values) => values.str()?.iter().flatten().map(str::to_string).collect(),
        None => Vec::new(),
    })
}

fn more_rows(rows: &mut Vec<(String, String)>, total: usize) {
    if total > MAX_FEATURES {
        rows.push((String::new(), String::new()));
        rows.push((
            String::new(),
            format!(
                "{} more under the pointer. Zoom in to see them.",
                total - MAX_FEATURES
            ),
        ));
    }
}

impl TextPopup {
    pub fn variant_details(
        state: &State,
        hgvs: &HgvsStatus,
        index: usize,
        contig_index: usize,
        left: u64,
        right: u64,
        y: Option<u64>,
    ) -> Result<Self, crate::Error> {
        let frame = state.variants[index].query(contig_index, left, right)?;
        let frame = match y {
            Some(y) => filter_rows(frame, y..y + 1)?,
            None => frame,
        };
        let contig = &state.contig_header.contigs[contig_index].name;
        let starts = frame.column(VariantSchema::START)?.u64()?;
        let references = frame.column(VariantSchema::REFERENCE)?.str()?;
        let alternates = frame.column(VariantSchema::ALTERNATE)?.list()?;
        let ids = frame.column(VariantSchema::IDS)?.list()?;
        let qualities = frame.column(VariantSchema::QUALITY_SCORE)?.f32()?;
        let filters = frame.column(VariantSchema::FILTERS)?.list()?;
        let info = frame.column(VariantSchema::INFO)?.str()?;
        let mut rows = Vec::new();
        for row in 0..frame.height().min(MAX_FEATURES) {
            if row > 0 {
                rows.push((String::new(), String::new()));
            }
            let start = starts.get(row).ok_or(gv_core::Error::NullValue {
                column: VariantSchema::START,
            })?;
            let reference = references.get(row).unwrap_or_default();
            let alternates = strings(alternates, row)?;
            let dot = |values: Vec<String>, separator: &str| {
                if values.is_empty() {
                    ".".to_string()
                } else {
                    values.join(separator)
                }
            };
            rows.extend([
                ("CHROM".to_string(), contig.clone()),
                ("POS".to_string(), start.to_string()),
                ("ID".to_string(), dot(strings(ids, row)?, ";")),
                ("REF".to_string(), reference.to_string()),
                ("ALT".to_string(), dot(alternates.clone(), ",")),
                (
                    "QUAL".to_string(),
                    qualities
                        .get(row)
                        .map_or_else(|| ".".to_string(), |quality| quality.to_string()),
                ),
                ("FILTER".to_string(), dot(strings(filters, row)?, ";")),
            ]);
            match info.get(row) {
                Some(fields) => rows.extend(fields.split(';').enumerate().map(|(field, value)| {
                    (
                        if field == 0 { "INFO" } else { "" }.to_string(),
                        value.to_string(),
                    )
                })),
                None => rows.push(("INFO".to_string(), ".".to_string())),
            }
            let HgvsStatus::Ready(engine) = hgvs else {
                rows.extend(
                    hgvs.help().into_iter().enumerate().map(|(line, text)| {
                        (if line == 0 { "HGVS" } else { "" }.to_string(), text)
                    }),
                );
                continue;
            };
            for alternate in &alternates {
                let label = if alternates.len() > 1 {
                    format!("HGVS {alternate}")
                } else {
                    "HGVS".to_string()
                };
                match variant_hgvs(state, engine, contig_index, start, reference, alternate)? {
                    Ok(hgvs) => {
                        rows.push((
                            label,
                            format!("{}:{}", hgvs.genomic_accession, hgvs.genomic),
                        ));
                        if let Some(genome) = &hgvs.reference_mismatch {
                            rows.push((
                                String::new(),
                                format!(
                                    "Warning: REF {reference} differs from the genome, which has {genome}."
                                ),
                            ));
                        }
                        let genes = hgvs
                            .transcripts
                            .iter()
                            .map(|transcript| &transcript.gene)
                            .unique()
                            .collect::<Vec<_>>();
                        for gene in genes {
                            rows.extend(
                                hgvs.transcripts
                                    .iter()
                                    .filter(|transcript| &transcript.gene == gene)
                                    .map(|transcript| {
                                        let preferred = if transcript.preferred {
                                            "  preferred"
                                        } else {
                                            ""
                                        };
                                        (
                                            String::new(),
                                            format!("{}{preferred}", transcript.label()),
                                        )
                                    }),
                            );
                        }
                    }
                    Err(skip) => rows.push((label, skip.to_string())),
                }
            }
        }
        more_rows(&mut rows, frame.height());
        Ok(Self {
            title: "Variant details (Esc to close)".to_string(),
            rows,
            scroll: 0,
        })
    }

    pub fn bed_details(
        state: &State,
        index: usize,
        contig_index: usize,
        left: u64,
        right: u64,
        y: u64,
    ) -> Result<Self, crate::Error> {
        const EXTRA_COLUMNS: [&str; 6] = [
            "thickStart",
            "thickEnd",
            "itemRgb",
            "blockCount",
            "blockSizes",
            "blockStarts",
        ];
        let frame = filter_rows(
            state.bed_intervals[index].query(contig_index, left, right)?,
            y..y + 1,
        )?;
        let contig = &state.contig_header.contigs[contig_index].name;
        let starts = frame.column(BedSchema::START)?.u64()?;
        let ends = frame.column(BedSchema::END)?.u64()?;
        let names = frame.column(BedSchema::NAME)?.str()?;
        let scores = frame.column(BedSchema::SCORE)?.u16()?;
        let strands = frame.column(BedSchema::STRAND)?.str()?;
        let extras = frame.column(BedSchema::EXTRA)?.str()?;
        let mut rows = Vec::new();
        for row in 0..frame.height().min(MAX_FEATURES) {
            if row > 0 {
                rows.push((String::new(), String::new()));
            }
            let start = starts.get(row).ok_or(gv_core::Error::NullValue {
                column: BedSchema::START,
            })?;
            let end = ends.get(row).ok_or(gv_core::Error::NullValue {
                column: BedSchema::END,
            })?;
            let or_dot = |value: Option<&str>| value.unwrap_or(".").to_string();
            rows.extend([
                ("chrom".to_string(), contig.clone()),
                (
                    "start".to_string(),
                    format!("{start} (BED chromStart {})", start - 1),
                ),
                ("end".to_string(), end.to_string()),
                ("length".to_string(), format!("{} bp", end + 1 - start)),
                ("name".to_string(), or_dot(names.get(row))),
                (
                    "score".to_string(),
                    scores
                        .get(row)
                        .map_or_else(|| ".".to_string(), |score| score.to_string()),
                ),
                ("strand".to_string(), or_dot(strands.get(row))),
            ]);
            if let Some(extra) = extras.get(row) {
                rows.extend(extra.split('\t').enumerate().map(|(column, value)| {
                    (
                        EXTRA_COLUMNS.get(column).map_or_else(
                            || format!("column {}", column + 7),
                            |name| name.to_string(),
                        ),
                        value.to_string(),
                    )
                }));
            }
        }
        more_rows(&mut rows, frame.height());
        Ok(Self {
            title: "BED feature details (Esc to close)".to_string(),
            rows,
            scroll: 0,
        })
    }
}
