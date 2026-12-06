mod repository;
mod signal;
pub use repository::{BigWig, IndexedBedGraph, PlainBedGraph, SignalRepositoryEnum};
pub use signal::{SignalSchema, SignalTable};
