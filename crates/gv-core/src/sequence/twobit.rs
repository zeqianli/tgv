use crate::contig_header::{Contig, ContigHeader};
use crate::error::Error;
use crate::intervals::Region;
use crate::sequence::Sequence;
use itertools::Itertools;
use std::collections::HashMap;
use std::io;
use twobit::TwoBitFile;

#[derive(Default)]
pub struct TwoBitSequenceRepository {
    contig_to_buffer_index: HashMap<String, usize>,
    buffers: Vec<TwoBitFile<io::BufReader<std::fs::File>>>,
    paths: Vec<String>,
}

impl TwoBitSequenceRepository {
    pub fn add_2bit_file(&mut self, path: &str) -> Result<(), Error> {
        let tb: TwoBitFile<io::BufReader<std::fs::File>> = twobit::TwoBitFile::open(path)
            .map_err(|e| Error::IOError(format!("Failed to open 2bit file {}: {}", path, e)))?;

        let buffer_index = self.buffers.len();
        tb.chrom_names().into_iter().for_each(|chrom_name| {
            self.contig_to_buffer_index.insert(chrom_name, buffer_index);
        });

        self.buffers.push(tb);
        self.paths.push(path.to_owned());

        Ok(())
    }

    pub fn reopen(&self) -> Result<Self, Error> {
        let mut reopened = Self::default();
        for path in &self.paths {
            reopened.add_2bit_file(path)?;
        }
        Ok(reopened)
    }

    pub fn read_contig_sequence(&mut self, contig_name: &str) -> Option<io::Result<Vec<u8>>> {
        let buffer_index = *self.contig_to_buffer_index.get(contig_name)?;
        Some(
            self.buffers[buffer_index]
                .read_sequence(contig_name, ..)
                .map(String::into_bytes)
                .map_err(io::Error::other),
        )
    }

    pub async fn query_sequence(
        &mut self,
        region: &Region,
        contig_header: &ContigHeader,
    ) -> Result<Sequence, Error> {
        let contig_name = contig_header
            .try_get(region.contig_index())?
            .get_sequence_name();

        if let Some(contig_name) = contig_name
            && let Some(buffer_index) = self.contig_to_buffer_index.get(contig_name)
        {
            let buffer = &mut self.buffers[*buffer_index];
            let sequence_string = buffer.read_sequence(
                contig_name,
                ((region.start() as usize).saturating_sub(1))..region.end() as usize,
            )?;
            Ok(Sequence {
                start: region.start(),
                sequence: sequence_string.into_bytes(),
                contig_index: region.contig_index(),
            })
        } else {
            Ok(Sequence {
                start: region.start(),
                sequence: Vec::new(),
                contig_index: region.contig_index(),
            })
        }
    }

    pub async fn get_all_contigs(&mut self) -> Result<Vec<Contig>, Error> {
        Ok(self
            .buffers
            .iter()
            .flat_map(|tb| {
                tb.chrom_names().into_iter().zip(tb.chrom_sizes()).map(
                    |(chrom_name, chrom_size)| {
                        Contig::new(chrom_name.as_str(), Some(chrom_size as u64))
                    },
                )
            })
            .collect_vec())
    }
}
