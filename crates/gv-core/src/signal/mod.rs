mod repository;
mod signal;
pub use repository::{BigWig, IndexedBedGraph, PlainBedGraph, PlainWig, SignalRepositoryEnum};
pub use signal::{SignalSchema, SignalTable};
