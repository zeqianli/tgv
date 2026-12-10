# Plan: bigWig, bedGraph, and CRAM tracks

Branch: `feat/bigwig-cram`.

This plan implements signal tracks (bigWig and bedGraph) and CRAM as a command-line input. The signal track wiring follows step 3 of [track-formats.md](design/track-formats.md); this plan adds CRAM, bedGraph, the test data, and the order of work. Wig files (`fixedStep` and `variableStep`) come later.

## Findings

### The CRAM query bug

noodles-cram 0.92, used through noodles 0.109, filters CRAI records only by reference sequence ID in `Query::read_next_container`, not by the query interval. Every query decodes every container on the contig and then drops the records outside the region. The reference was fetched only once per contig, and that part works.

Measured on a valid 2 Mb chr20 CRAM, with record counts identical to samtools and the BAM:

| Region | noodles 0.109 | noodles 0.121 |
|---|---|---|
| 1 kb | 20.3 s | 60 ms |
| 200 bp | 19.7 s | 23 ms |
| 50 kb | 20.6 s | 261 ms |

noodles-cram 0.100.0 fixes it ([#396](https://github.com/zaeleus/noodles/pull/396)), which also filters records by reference sequence ID. noodles-cram 0.97.0 fixes a CRAI parsing bug ([#408](https://github.com/zaeleus/noodles/pull/408)). On the full 300x chr20 CRAM, noodles 0.121 answers a 1 kb query in about 100 ms.

### The old CRAM test file

`crates/tgv/tests/large_data/HG002.GRCh38.300x_chr20.cram` is broken:

- It has no EOF block, so the conversion was cut short. `samtools quickcheck` fails and `samtools index` can't index it. samtools and IGV only warn about a missing EOF.
- The header names `chrEBV` and the hs38d1 decoys, which `hg38.fa` doesn't have, so samtools switched to `embed_ref=2`. That is why the file opened without the FASTA.

It is replaced by the CRAM in `test/output` (see the test data section below).

### Upgrade size

Bumping noodles from 0.109 to 0.121 gives five compile errors, all in `gv-core`: the CRAM `Query` is now a reader with `Query::records`, and two VCF API changes in `variant/variant.rs` and `variant/repository.rs`.

### References and CRAM decoding

noodles checks each slice's reference MD5 against the uppercase sequence. Uppercase MD5s for the GRCh38 no-alt analysis set and the HGVS genome (`~/.tgv/hg38/hgvs/genome/GRCh38.fna`, RefSeq names):

| Contig | Same sequence |
|---|---|
| chr1, chr20, chrX, and chrM | Yes |
| chr21 and chrY | No: the analysis set masks regions |

The full 300x CRAM decodes on chr20 with either the analysis set FASTA or UCSC `hg38.fa`, which has the same sequence as `hg38.2bit`. tgv's own UCSC reference can decode most contigs, but CRAMs aligned to the analysis set need their own FASTA for chr21 and chrY.

`~/.tgv/hg38` holds three copies of the genome: `hg38.2bit` (820 MB), `hgvs/genome/GRCh38.fna` (3.3 GB), and a leftover `hgvs/genome/GRCh38.fna.gz` (970 MB).

## Test data

Everything is in `test/output`, which is ignored by git.

| File | Contents |
|---|---|
| `HG002.GRCh38.300x_chr20.bam` and `.bai` | Illumina 300x, chr20 |
| `HG002.GRCh38.300x_chr20.cram` and `.crai` | The same records, 124,888,117, with `M5` tags on all 2,580 `@SQ` lines. Made with `samtools view -T <fna> -C --output-fmt-option embed_ref=0`. |
| `GRCh38_no_alt_plus_hs38d1_analysis_set.fna` and `.fai` | The BAM's reference, from NCBI. Decodes the CRAM. |
| `HG002.GRCh38.haplotagged.chr20.bam` and `.bai` | PacBio CCS, chr20 |
| `bigwig/HG002.GRCh38.cpg_pileup.{combined,hap1,hap2}.bw` | PacBio Revio HG002 CpG methylation, 10 zoom levels, 195 contigs |
| `bigwig/HG002.300x.chr20.coverage.bedgraph` | `samtools depth` of the 300x BAM on chr20, run-length merged, about 1.3 GB |
| `bigwig/GRCh38.chrom.sizes` | From the analysis set `.fai` |

Still to make, with `bgzip`, `tabix`, and the `bigtools` CLI:

- `HG002.300x.chr20.coverage.bedgraph.gz` and `.tbi`: the indexed bedGraph case.
- `HG002.300x.chr20.coverage.bw`: a bigWig whose values must equal tgv's coverage track, since `samtools depth` drops the same reads that tgv hides by default.
- `HG002.300x.chr20_30M-32M.coverage.bedgraph`: a small plain bedGraph.

Committed fixtures for CI come from the small covid data in `crates/tgv/tests/data`: a CRAM made from `covid.sorted.bam` and `covid.fa`, and a bigWig and bedGraph of its coverage.

## Steps

Each step is one commit and includes its documentation updates.

### 1. End-to-end harness

Before the features, add end-to-end tests that run the real app on the large data, so each later step is checked in the running app.

- Add `crates/tgv/tests/large_data_app.rs`, using `AppHarness` from `tests/support`. Every test is `#[ignore = "requires large local data"]`.
- The data directory is `TGV_LARGE_DATA`, defaulting to `<workspace>/test/output`. A missing file skips the test with a message.
- Cases that exist now: open the 300x BAM at `chr20:31000000`, pan, zoom, and check the coverage depth in the sidebar and the hover text.
- Each later step adds its cases here: CRAM against BAM, then signal tracks against coverage.
- Run the app by hand in the terminal and the window for each step, as a check of what tests don't cover.

### 2. Upgrade noodles to 0.121

- Fix the five compile errors.
- Run the full test suite.

### 3. CRAM on the command line and with `:e`

- **Reader:** `CramRepository` uses the async CRAM reader, reopened for each query like `BamRepository`. Remove the unused `crai_path`, `fai_path`, and commented-out index fields.
- **Reference:** replace the `fasta` and `fai` strings in `AlignmentPath::Cram` with a `CramReference` enum. tgv chooses one in this order:
  1. The `-g` FASTA.
  2. The local 2bit cache of a UCSC reference, through a `fasta::repository::Adapter` that reads whole contigs from `TwoBitSequenceRepository`, with names matched through `ContigHeader` aliases.
  3. No reference. CRAMs with embedded references decode. A query that needs a reference fails with an error that suggests `-g` or `tgv download`.
- **Errors:** turn an MD5 mismatch into a structured `CramReferenceMismatch { file, contig }` error that names the contig and suggests passing the CRAM's own FASTA.
- **Classification:** `classify_and_build_tracks` accepts `.cram` and takes the `Reference`.
- **Session files:** the `reference` field of a CRAM track becomes optional.
- **Out of scope:** CRAM in S3, and a fallback to the UCSC API when there is no local 2bit.
- **Tests:** CRAM against BAM at the same loci in `large_data_app.rs`: the same reads, coverage, and rendered rows. A committed covid CRAM case in `offline_app.rs`.
- **Docs:** `doc/src/usage.md` and `doc/src/session.md`.

### 4. Signal data in `gv-core`

As in track-formats step 3, with bedGraph added:

- **Settings:** `FilePath::SignalPath(String)`. Extensions: `.bw`, `.bigwig`, `.bedgraph`, `.bedgraph.gz`, `.bdg`, and `.bg`.
- **Repository:** `RepositoryFileIndex::Signal(usize)` and `SignalRepositoryEnum`:
  - `BigWig`, through `bigtools::BigWigRead`.
  - `PlainBedGraph`: parsed whole when opened, like `PlainBed`.
  - `IndexedBedGraph`: bgzipped with a `.tbi` or `.csi` index, read by region, like `IndexedBed`.
- **Table:** `SignalTable` with `CONTIG_INDEX`, `START`, `END`, `MEAN`, `MIN`, and `MAX`, and `bases_per_row`. Coordinates are one-based and inclusive; bedGraph's zero-based starts convert when read.
- **Resolution:** `LoadRequest` gets `bases_per_column`. bigWig reads the coarsest zoom level whose `reduction_level` is at most `bases_per_column`, and raw values below that. bedGraph always reads raw values. `has_complete_data(region, bases_per_column)` also checks the resolution.
- **State and registry:** `State.signals`, `add_signal_track`, `TrackRegistry` support, and `after_removal`.

### 5. Viewer, terminal UI, and GUI

- **Layout:** `AreaType::Signal(TrackId)`, with a desired height of 4.
- **Binning:** screen columns by mean, as IGV does by default, reusing `get_linear_space`.
- **Scale:** autoscale to the visible maximum with `round_up_max_coverage`, moved out of `coverage.rs` to be shared. Negative values clamp at 0, with the real minimum in the label.
- **Drawing:** the coverage bar renderers in both `tgv` and `tgv-gui`.
- **Sidebar and hover:** the data range in the sidebar; the value (or mean, minimum, and maximum of the column) on hover.
- **Motions:** `w` and `b` on a signal track move between exons, as on the reference.
- **Tests:** in `large_data_app.rs`, the coverage bigWig and bedGraph values equal the BAM coverage at the same loci, and the methylation bigWigs open, zoom out to the whole contig, and pan. Committed covid bigWig and bedGraph cases in `offline_app.rs`.

### 6. MCP, session files, and docs

- **Server:** a `signal` SQL table keyed by `track_id`, `contig_index`, and `start`, with "Scope: region", and `TrackKind::Signal`. The server reads raw values, limited by `MAX_QUERY_WIDTH`.
- **Session files:** read and write signal tracks in `gv-viewer/src/session.rs`.
- **Docs:** `doc/src/usage.md`, `doc/src/session.md`, `doc/dev/server/query.md`, `doc/dev/server/dataset.md`, and the CLI help.

## Later

- Wig files.
- Delete the leftover `GRCh38.fna.gz` after HGVS prepare, saving about 1 GB.
- Have ferro-hgvs read the 2bit instead of its own genome FASTA, which drops about 4.3 GB from the HGVS download.
- Look up CRAM references by `M5` in htslib's `REF_CACHE`.
- Delete the truncated CRAM in `crates/tgv/tests/large_data`.
