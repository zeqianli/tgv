mod repository;
mod wig;
pub use repository::{BigWig, IndexedBedGraph, PlainBedGraph, PlainWig, WigRepositoryEnum};
pub use wig::{WigSchema, WigTable};
