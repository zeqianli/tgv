use super::{
    bed::{BedColumns, BedSchema, BedTable},
    edit::BedHistory,
};
use crate::{
    alignment::is_url,
    error::Error,
    formats::FileFormat,
    intervals::{Region, is_ucsc_data_line},
    object_storage::{
        S3Object, index_contigs, read_local_tabix_or_csi_index, read_tabix_or_csi_index,
    },
    settings::{FilePath, file_name},
};
use bigtools::{BigBedRead, utils::reopen::ReopenableFile};
use futures::TryStreamExt;
use noodles::{bgzf, csi, csi::BinningIndex};
use opendal::{FuturesAsyncReader, Operator};
use polars::prelude::*;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, Cursor},
};
use tokio_util::compat::Compat;

pub struct PlainBed {
    pub path: String,
    pub(super) contigs: Vec<String>,
    pub(super) whole_file: DataFrame,
    pub(super) header_lines: Vec<String>,
    pub(super) column_count: usize,
    pub(super) sorted_on_load: bool,
    pub history: BedHistory,
}

impl PlainBed {
    pub(super) const CONTIG: &'static str = "contig";

    fn open(path: &str) -> Result<Self, Error> {
        let failed = |operation| {
            move |source| Error::FileOperationError {
                operation,
                path: path.into(),
                source,
            }
        };
        let file = File::open(path).map_err(failed("open the BED"))?;
        let lines: Box<dyn BufRead> =
            if FileFormat::from_path(path) == Some(FileFormat::BgzippedBed) {
                Box::new(BufReader::new(bgzf::io::Reader::new(file)))
            } else {
                Box::new(BufReader::new(file))
            };
        Self::parse(path, lines).map_err(|error| match error {
            Error::FileIOError(source) => failed("read the BED")(source),
            error => error,
        })
    }

    async fn open_remote(object: &S3Object, operator: &Operator) -> Result<Self, Error> {
        const READ: &str = "read the BED";
        let bytes = Cursor::new(object.read_all(operator, READ).await?);
        let lines: Box<dyn BufRead> =
            if FileFormat::from_path(&object.url) == Some(FileFormat::BgzippedBed) {
                Box::new(BufReader::new(bgzf::io::Reader::new(bytes)))
            } else {
                Box::new(bytes)
            };
        Self::parse(&object.url, lines).map_err(|error| match error {
            Error::FileIOError(source) => object.read_error(READ)(source),
            error => error,
        })
    }

    fn parse(path: &str, lines: impl BufRead) -> Result<Self, Error> {
        let mut columns = BedColumns::default();
        let mut row_contigs: Vec<String> = Vec::new();
        let mut header_lines = Vec::new();
        for line in lines.lines() {
            let line = line?;
            if !is_ucsc_data_line(&line) {
                if !line.trim_end().is_empty() {
                    header_lines.push(line);
                }
                continue;
            }
            row_contigs.push(line.split('\t').next().unwrap_or_default().to_owned());
            columns.push_line(&line, 0)?;
        }
        let column_count = columns.standard_columns.max(3);
        let frame = columns
            .into_frame()?
            .lazy()
            .with_columns([lit(Series::new(Self::CONTIG.into(), row_contigs))])
            .collect()?;
        let sorted_on_load = is_sorted(&frame)?;
        let contigs = frame
            .column(Self::CONTIG)?
            .unique_stable()?
            .str()?
            .iter()
            .flatten()
            .map(str::to_owned)
            .collect();
        let whole_file = frame
            .lazy()
            .sort(
                [BedSchema::START, BedSchema::END, BedSchema::ROW_ID],
                SortMultipleOptions::default(),
            )
            .collect()?;
        Ok(Self {
            path: path.to_owned(),
            contigs,
            whole_file,
            header_lines,
            column_count,
            sorted_on_load,
            history: BedHistory::new(true),
        })
    }

    fn empty(name: String) -> Result<Self, Error> {
        let mut whole_file = BedColumns::default().into_frame()?;
        whole_file.with_column(Column::new(Self::CONTIG.into(), Vec::<String>::new()))?;
        Ok(Self {
            path: name,
            contigs: Vec::new(),
            whole_file,
            header_lines: Vec::new(),
            column_count: 3,
            sorted_on_load: true,
            history: BedHistory::new(false),
        })
    }

    fn read_contigs(&self) -> Vec<(String, Option<u64>)> {
        self.contigs
            .iter()
            .map(|name| (name.clone(), None))
            .collect()
    }

    pub fn duplicate(&self, name: String) -> Self {
        Self {
            path: name,
            contigs: self.contigs.clone(),
            whole_file: self.whole_file.clone(),
            header_lines: self.header_lines.clone(),
            column_count: self.column_count,
            sorted_on_load: self.sorted_on_load,
            history: BedHistory::new(false),
        }
    }

    fn read_bed(&self, region: &Region, contig_name: Option<&str>) -> Result<BedTable, Error> {
        let contig_index = region.contig_index();
        let Some(name) = contig_name else {
            return BedColumns::default().into_table(contig_index, (1, u64::MAX));
        };
        let data = self
            .whole_file
            .clone()
            .lazy()
            .filter(col(Self::CONTIG).eq(lit(name)))
            .drop(cols([Self::CONTIG]))
            .collect()?;
        BedTable::whole_contig(&data, contig_index)
    }
}

pub struct IndexedBed {
    path: String,
    reader: csi::io::IndexedReader<bgzf::io::Reader<File>, Box<dyn BinningIndex>>,
    contigs: Vec<String>,
}

impl IndexedBed {
    fn open(path: &str, index: Box<dyn BinningIndex>) -> Result<Self, Error> {
        let contigs = index_contigs(&index);
        let file = File::open(path).map_err(|source| Error::FileOperationError {
            operation: "open the BED",
            path: path.into(),
            source,
        })?;
        Ok(Self {
            path: path.to_owned(),
            reader: csi::io::IndexedReader::new(file, index),
            contigs,
        })
    }

    fn read_contigs(&self) -> Vec<(String, Option<u64>)> {
        self.contigs
            .iter()
            .map(|name| (name.clone(), None))
            .collect()
    }

    fn read_bed(&mut self, region: &Region, contig_name: Option<&str>) -> Result<BedTable, Error> {
        let contig_index = region.contig_index();
        let mut columns = BedColumns::default();
        let Some(name) = contig_name else {
            return columns.into_table(contig_index, (1, u64::MAX));
        };
        for record in self.reader.query(&region.to_noodles_region(name)?)? {
            columns.push_line(record?.as_ref(), contig_index)?;
        }
        columns.into_table(contig_index, (region.start(), region.end()))
    }
}

pub struct RemoteIndexedBed {
    object: S3Object,
    operator: Operator,
    reader: csi::r#async::io::IndexedReader<
        bgzf::r#async::io::Reader<Compat<FuturesAsyncReader>>,
        Box<dyn BinningIndex + Send + Sync>,
    >,
    contigs: Vec<String>,
}

impl RemoteIndexedBed {
    const QUERY: &str = "query the BED";

    async fn open(
        object: S3Object,
        operator: Operator,
        index: Box<dyn BinningIndex + Send + Sync>,
    ) -> Result<Self, Error> {
        let contigs = index_contigs(&index);
        let stream = object.open_read(&operator, "open the BED").await?;
        Ok(Self {
            reader: csi::r#async::io::IndexedReader::new(stream, index),
            object,
            operator,
            contigs,
        })
    }

    fn read_contigs(&self) -> Vec<(String, Option<u64>)> {
        self.contigs
            .iter()
            .map(|name| (name.clone(), None))
            .collect()
    }

    async fn read_bed(
        &mut self,
        region: &Region,
        contig_name: Option<&str>,
    ) -> Result<BedTable, Error> {
        let contig_index = region.contig_index();
        let mut columns = BedColumns::default();
        let Some(name) = contig_name else {
            return columns.into_table(contig_index, (1, u64::MAX));
        };
        let query_region = region.to_noodles_region(name)?;
        *self.reader.get_mut() = bgzf::r#async::io::Reader::new(
            self.object.open_read(&self.operator, Self::QUERY).await?,
        );
        let read_error = self.object.read_error(Self::QUERY);
        let mut query = self.reader.query(&query_region).map_err(&read_error)?;
        while let Some(record) = query.try_next().await.map_err(&read_error)? {
            columns.push_line(record.as_ref(), contig_index)?;
        }
        columns.into_table(contig_index, (region.start(), region.end()))
    }
}

pub struct BigBed {
    path: String,
    reader: BigBedRead<ReopenableFile>,
}

impl BigBed {
    fn open(path: &str) -> Result<Self, Error> {
        Ok(Self {
            path: path.to_owned(),
            reader: BigBedRead::open_file(path)?,
        })
    }

    fn read_contigs(&self) -> Vec<(String, Option<u64>)> {
        self.reader
            .chroms()
            .iter()
            .map(|chrom| (chrom.name.clone(), Some(u64::from(chrom.length))))
            .collect()
    }

    fn read_bed(&mut self, region: &Region, contig_name: Option<&str>) -> Result<BedTable, Error> {
        let contig_index = region.contig_index();
        let mut columns = BedColumns::default();
        let Some(name) = contig_name else {
            return columns.into_table(contig_index, (1, u64::MAX));
        };
        let (start, end) = region.to_zero_based_u32_bounds();
        for entry in self.reader.get_interval(name, start, end)? {
            let entry = entry?;
            if region.overlaps_zero_based(entry.start, entry.end) {
                let mut line = format!("{name}\t{}\t{}", entry.start, entry.end);
                if !entry.rest.is_empty() {
                    line.push('\t');
                    line.push_str(&entry.rest);
                }
                columns.push_line(&line, contig_index)?;
            }
        }
        columns.into_table(contig_index, (region.start(), region.end()))
    }
}

pub enum BedRepositoryEnum {
    Bed(PlainBed),
    IndexedBed(IndexedBed),
    BigBed(BigBed),
    RemoteIndexedBed(Box<RemoteIndexedBed>),
}

impl BedRepositoryEnum {
    pub async fn new(path: &str) -> Result<Self, Error> {
        if is_url(path) {
            return Self::new_remote(path).await;
        }
        match FileFormat::from_path(path) {
            Some(FileFormat::BigBed) => Ok(Self::BigBed(BigBed::open(path)?)),
            Some(FileFormat::BgzippedBed) => {
                if let Some(index) = read_local_tabix_or_csi_index(path)? {
                    Ok(Self::IndexedBed(IndexedBed::open(path, index)?))
                } else {
                    Ok(Self::Bed(PlainBed::open(path)?))
                }
            }
            _ => Ok(Self::Bed(PlainBed::open(path)?)),
        }
    }

    async fn new_remote(url: &str) -> Result<Self, Error> {
        let format = FileFormat::from_path(url);
        if format == Some(FileFormat::BigBed) {
            return Err(Error::UnsupportedRemoteFormat {
                url: url.to_owned(),
                format: FileFormat::BigBed.spec().name,
            });
        }
        let object = S3Object::parse(url)?;
        let operator = object.operator().await?;
        if format == Some(FileFormat::BgzippedBed)
            && let Some(index) = read_tabix_or_csi_index(&object, &operator).await?
        {
            return Ok(Self::RemoteIndexedBed(Box::new(
                RemoteIndexedBed::open(object, operator, index).await?,
            )));
        }
        Ok(Self::Bed(PlainBed::open_remote(&object, &operator).await?))
    }

    pub fn untitled(file_path: &FilePath) -> Result<Self, Error> {
        Ok(Self::Bed(PlainBed::empty(file_path.to_string())?))
    }

    pub fn path(&self) -> &str {
        match self {
            Self::Bed(file) => &file.path,
            Self::IndexedBed(file) => &file.path,
            Self::BigBed(file) => &file.path,
            Self::RemoteIndexedBed(file) => &file.object.url,
        }
    }

    pub fn as_editable_mut(&mut self) -> Result<&mut PlainBed, Error> {
        match self {
            Self::Bed(file) => Ok(file),
            Self::IndexedBed(_) | Self::BigBed(_) | Self::RemoteIndexedBed(_) => {
                Err(Error::ReadOnlyBed {
                    name: file_name(self.path()).to_owned(),
                })
            }
        }
    }

    pub fn is_modified(&self) -> bool {
        match self {
            Self::Bed(file) => file.history.is_modified(),
            Self::IndexedBed(_) | Self::BigBed(_) | Self::RemoteIndexedBed(_) => false,
        }
    }

    pub fn is_indexed(&self) -> bool {
        !matches!(self, Self::Bed(_))
    }

    pub fn read_contigs(&self) -> Vec<(String, Option<u64>)> {
        match self {
            Self::Bed(file) => file.read_contigs(),
            Self::IndexedBed(file) => file.read_contigs(),
            Self::BigBed(file) => file.read_contigs(),
            Self::RemoteIndexedBed(file) => file.read_contigs(),
        }
    }

    pub async fn read_bed(
        &mut self,
        region: &Region,
        contig_name: Option<&str>,
    ) -> Result<BedTable, Error> {
        match self {
            Self::Bed(file) => file.read_bed(region, contig_name),
            Self::IndexedBed(file) => file.read_bed(region, contig_name),
            Self::BigBed(file) => file.read_bed(region, contig_name),
            Self::RemoteIndexedBed(file) => file.read_bed(region, contig_name).await,
        }
    }
}

fn is_sorted(frame: &DataFrame) -> Result<bool, Error> {
    let contigs = frame.column(PlainBed::CONTIG)?.str()?;
    let starts = frame.column(BedSchema::START)?.u64()?;
    let mut finished = HashSet::new();
    let mut previous: Option<(&str, u64)> = None;
    for (contig, start) in contigs.iter().zip(starts.iter()) {
        let (contig, start) = (
            contig.expect("BED contigs are non-null"),
            start.expect("BED starts are non-null"),
        );
        match previous {
            Some((previous_contig, previous_start)) if previous_contig == contig => {
                if start < previous_start {
                    return Ok(false);
                }
            }
            Some((previous_contig, _)) => {
                finished.insert(previous_contig);
                if finished.contains(contig) {
                    return Ok(false);
                }
            }
            None => {}
        }
        previous = Some((contig, start));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bed::BedSchema, intervals::Focus, intervals::IntervalTable};
    use noodles::tabix;
    use rstest::rstest;
    use std::io::Write as _;
    use tempfile::TempDir;

    const SIMPLE_BED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tgv/tests/data/simple.bed");
    const BIGBED: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tgv/tests/data/cache/GCF_000005845.2/GCF_000005845.2_ASM584v2.ncbiGene.bb"
    );

    fn region(contig_index: usize, start: u64, end: u64) -> Region {
        Region {
            focus: Focus {
                contig_index,
                position: (start + end) / 2,
            },
            half_width: (end - start) / 2,
        }
    }

    #[rstest]
    #[case::plain(false)]
    #[case::indexed(true)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reads_bed_by_region(#[case] indexed: bool) {
        let dir = TempDir::new().unwrap();
        let path = if indexed {
            let path = dir
                .path()
                .join("simple.bed.gz")
                .to_str()
                .unwrap()
                .to_owned();
            let mut writer = bgzf::io::Writer::new(File::create(&path).unwrap());
            writer
                .write_all(&std::fs::read(SIMPLE_BED).unwrap())
                .unwrap();
            writer.finish().unwrap();
            tabix::fs::write(
                format!("{path}.tbi"),
                &noodles::bed::fs::index(&path).unwrap(),
            )
            .unwrap();
            path
        } else {
            SIMPLE_BED.to_owned()
        };
        let mut repository = BedRepositoryEnum::new(&path).await.unwrap();
        assert_eq!(repository.is_indexed(), indexed);
        let viewed = region(1, 88_000, 88_300);
        let table = repository.read_bed(&viewed, Some("chr20")).await.unwrap();
        assert!(table.has_complete_data(&viewed));
        let rows = table.query(1, viewed.start(), viewed.end()).unwrap();
        let column = |name: &str| -> Vec<u64> {
            rows.column(name)
                .unwrap()
                .u64()
                .unwrap()
                .into_no_null_iter()
                .collect()
        };
        assert_eq!(column(BedSchema::START), [88_001, 88_013, 88_101]);
        assert_eq!(column(BedSchema::END), [88_010, 88_013, 88_200]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reads_bigbed_by_region() {
        let mut repository = BedRepositoryEnum::new(BIGBED).await.unwrap();
        assert!(repository.is_indexed());
        let (name, _) = repository.read_contigs().remove(0);

        let viewed = region(0, 1, 20_000);
        let table = repository.read_bed(&viewed, Some(&name)).await.unwrap();
        assert!(table.has_complete_data(&viewed));
        let rows = table.query(0, viewed.start(), viewed.end()).unwrap();
        assert!(rows.height() > 0);
        let names = rows.column(BedSchema::NAME).unwrap().str().unwrap();
        let strands = rows.column(BedSchema::STRAND).unwrap().str().unwrap();
        assert!(names.iter().all(|name| name.is_some()));
        assert!(
            strands
                .iter()
                .all(|strand| matches!(strand, Some("+" | "-")))
        );
        let starts = rows.column(BedSchema::START).unwrap().u64().unwrap();
        assert!(starts.into_no_null_iter().all(|start| start >= 1));
    }
}
