use crate::{
    contig_header::{Contig, ContigHeader},
    error::Error,
    intervals::Region,
    sequence::Sequence,
};
use noodles::fasta::{
    fai::Index,
    io::{
        BufReader,
        indexed_reader::{Builder, IndexedReader},
    },
};

pub struct IndexedFastaSequenceRepository {
    pub path: String,

    index: Index,

    reader: IndexedReader<BufReader<std::fs::File>>,
}

impl IndexedFastaSequenceRepository {
    pub fn new(path: String) -> Result<Self, Error> {
        let reader = Builder::default().build_from_path(&path)?;
        let index = reader.index().clone();
        Ok(Self {
            path,
            index,
            reader,
        })
    }
}

impl IndexedFastaSequenceRepository {
    pub async fn query_sequence(
        &mut self,
        region: &Region,
        contig_header: &ContigHeader,
    ) -> Result<Sequence, Error> {
        let name = contig_header
            .try_get(region.contig_index())?
            .get_sequence_name();
        let sequence = if let Some(name) = name {
            self.reader
                .query(&region.to_noodles_region(name)?)?
                .sequence()
                .as_ref()
                .to_vec()
        } else {
            vec![]
        };

        Ok(Sequence {
            start: region.start(),

            // FIXME: pre-allocate the sequence array to read more efficiently
            sequence,
            contig_index: region.contig_index(),
        })
    }

    pub async fn close(&mut self) -> Result<(), Error> {
        Ok(())
    }

    pub async fn get_all_contigs(&mut self) -> Result<Vec<Contig>, Error> {
        Ok(self
            .index
            .as_ref()
            .iter()
            .map(|record| Contig::new(record.name().to_string().as_ref(), Some(record.length())))
            .collect::<Vec<Contig>>())
    }
}
