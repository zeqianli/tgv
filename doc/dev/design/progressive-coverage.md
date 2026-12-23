# Progressive loading of BAM coverage and reads

**Design goal.** Show useful data immediately, then refine the same view
without requiring another zoom gesture. A user who stops over a deep locus
should see coverage first, then read bodies, and finally annotations on the
rows they can inspect. A warm cache can skip intermediate steps.

**Status.** The GUI implements the BAI preview, background coverage scans,
and the existing full alignment view. The read geometry stage, adaptive
read loading, and persistent cache described below are proposed. The
[implemented coverage path](#current-gui-coverage) is documented separately
at the end of this note.

## Proposed architecture

Make three decisions independently for each track. Zoom determines which
details are legible. The estimated work and available memory determine what
to load and retain. User activity determines when to start expensive work.

```mermaid
flowchart TD
    V["Viewport, visible rows, and filters"] --> P["Plan work for each track"]
    B["BAI offsets and observed costs"] --> P
    P --> F["Show cached data or the BAI estimate"]
    P --> Q["Request missing data in the background"]
    Q --> R["Memory cache"]
    R -->|Miss| D["Indexed disk cache"]
    D -->|Miss| S["Stream local or S3 BAM chunks"]
    S --> C["Accumulate measured coverage"]
    S -->|Within budget| G["Keep compact read geometry and CIGARs"]
    G --> L["Stack reads and select visible rows"]
    L --> A["Decode annotations for those rows"]
    R -->|Hit| U["Publish a matching snapshot"]
    D -->|Hit| U
    C --> U
    L --> U
    A --> U
    U --> F
```

The arrows to the snapshot represent independent updates. Coverage can
appear while layout is running. Cached geometry can appear before a missing
coverage tile arrives. Every frame must identify the source, contig, region,
filter policy, and request generation it represents. Cancel obsolete work
and reject late results before publishing them. Completed, reusable tiles
can still enter the cache.

| Owner | Responsibility in the proposed design |
|---|---|
| `gv-core` | Read indexed chunks, compute coverage and compact read data, and manage cached products. |
| `gv-session` | Own the dataset and serve complete records for explicit queries, including MCP requests. |
| `gv-viewer` | Choose useful detail, map stacked rows to display rows, and prepare visible items. |
| `tgv-gui` | Schedule refinements, publish immutable snapshots, and paint the latest compatible frame. |

Start with the GUI. Keep the analytical path available for SQL, sorting,
and filters that require full records. A partial display cache must never
silently limit a query to the reads on screen.

## How much work to do

A 100 kb viewport can cover almost no reads between capture targets and
millions of records over a deep target. Even within one locus, the cheapest
representation can differ between short-read and long-read tracks.

1. Estimate compressed I/O from the merged BAI chunks for the padded
   interval. Where reference metadata is available, the contig's compressed
   byte span divided by its mapped record count gives a rough initial cost
   per record. Treat this as a hint. Long alignments, placed unmapped reads,
   uneven compression, and windows narrower than 16,384 bases can skew it.
2. During the scan, measure record count, CIGAR operation count, sequence
   bases, and modification calls as they become available. Track processing
   time and retained bytes per source. Bound work across tracks as well as
   per track so opening several deep BAMs cannot multiply the memory budget
   unchecked.
3. If geometry grows too large, stop retaining it and finish coverage if the
   I/O budget allows. Otherwise keep the last complete representation.
   Never present an interrupted scan as measured depth for the whole view.
4. While panning, reuse complete results. Once movement settles, refine the
   visible region and a small margin. Leave headroom between upgrade and
   downgrade thresholds to avoid flicker near a cost limit.

A first prototype can use compressed bytes and actual record counts, then
add a CIGAR budget. Measure time to the first useful frame, time to complete
detail, redraw latency, and peak memory before tuning thresholds. The
fixed limits in the current GUI are a baseline for comparison.

## From coverage to individual reads

Extend the existing scan to optionally emit one compact record per read.
Keep its reference span, clipping bounds, strand, flags, MAPQ, and original
BAM virtual offset. Retain packed CIGAR operations when affordable. Draw a
plain read body first, then show gaps, insertions, and clips as the scale
permits. Add mismatch colors and modifications when useful, and draw
letters once they fit. A coarse body alone cannot establish whether a read
contributes a base at a particular position.

Assign rows once per layout. Select occupied rows across the horizontal
viewport, then apply vertical scrolling and prepare annotations for those
rows plus a margin. Share this mapping with hit testing. Preserve coverage
over all qualifying reads. See [empty rows in the read stack](read-stacking.md)
for the difference between cached row indexes and displayed rows.

For deep stacks, compare the measured heap prototype with a segment tree
that preserves first-fit placement in input order. Soft clips can reorder
effective starts, and explicitly sorted or paired reads need their own
ordering checks. For modifications, walk ordered query positions alongside
the CIGAR while preserving probability and source order. This avoids
restarting [the CIGAR search](../../../crates/gv-core/src/alignment/tables.rs)
for every call.

[GW's streaming renderer](https://github.com/kcleal/gw/blob/972f13530fbe540fa057d53039128d5c5c1e11e6/src/hts_funcs.cpp#L1054-L1150)
retains row boundaries while drawing and recycling batches of 1,500 reads.
Its [row index](https://github.com/kcleal/gw/blob/972f13530fbe540fa057d53039128d5c5c1e11e6/src/segments.cpp#L1301-L1369)
accelerates first-fit searches. For TGV, retaining compact geometry within
budget lets a user scroll or inspect a read without repeating the entire
scan. For an oversized region, coverage remains the fallback.

## Proposed disk cache and random access

Cache reusable products as the user browses. The original BAM remains
authoritative. A cache miss, eviction, or failed write should leave the
source path usable.

```mermaid
flowchart TD
    I["Genomic interval"] --> T["Find overlapping tiles in SQLite"]
    T --> C["Coverage bins at the requested resolution"]
    T --> O["Read IDs overlapping the interval"]
    O --> G["Mapped geometry columns"]
    G --> V["Visible reads or a selected read"]
    V --> X["Per-read offsets into packed arrays"]
    X --> K["CIGAR operations"]
    X --> M["Mismatches and modifications"]
    V -->|Missing detail| B["Group BAM virtual offsets by BGZF block"]
    B --> S["Fetch blocks and decode selected records"]
```

There are two lookups. A genomic interval finds tiles and their overlapping
reads. A read ID finds its variable-length data through array offsets.
Memory mapping helps with the second lookup only if the renderer avoids
scanning the full table on each frame.

| Product | Proposed storage and access |
|---|---|
| Catalog | SQLite via the existing SQLx dependency. Track source identity, tile bounds, resolution, completeness, file location, size, and last use. |
| Measured coverage | Persist aligned-base sums and covered interval lengths per bin. Combine adjacent bins by summing both fields, including zero-depth bases in the denominator. Keep finer data for exact boundary queries. |
| Geometry | Uncompressed Arrow IPC columns indexed by contig and tile. Keep stacking rows in memory because filters, sorting, and pairing change them. |
| CIGARs | Arrow `List<UInt32>` or equivalent offsets and packed operations. A read's two adjacent offsets delimit its slice. |
| Derived annotations | Separate per-read arrays for modifications and reference mismatches. Load only the required columns and read ranges. |
| Sequences, qualities, and other tags | Read from BAM on demand. Coalesce nearby block requests, particularly for S3. Consider a bounded compressed block cache if repeated fetches dominate. |

Start with logical tiles of 16,384 bases. Tile `i` starts at
`i × 16,384 + 1` and ends at the smaller of `(i + 1) × 16,384` and
the contig length. Store a long read's payload once, owned by its start
tile. Index its overlap with every tile it spans. A query that starts in
the middle of a read must discover its owner even if that tile has never
been browsed. Populate overlap entries from indexed overlap queries,
deduplicate by source and BAM virtual offset, and fetch missing payloads
from BAM. Never use a transient DataFrame row ID as a persistent key.

Group small logical tiles into immutable physical files to limit file count.
Use the catalog to locate the file and record batch. A 64-base resolution
track over 3.1 billion bases takes about 194 MB for one four-byte value per
bin before metadata. The actual footprint depends on sum widths, stored
lengths, and resolution levels. Populate only visited regions initially.

### Arrow IPC and Parquet

Prototype [Arrow IPC files](https://arrow.apache.org/docs/format/Columnar.html#ipc-file-format)
for frequently accessed data. Their footers locate record batches, and
uncompressed buffers can be memory mapped. Polars 0.55 exposes column
projection and an unsafe memory-mapped reader. Enable the IPC feature
explicitly, validate cache files, and ensure their contents remain valid
for the full mapping lifetime. Measure copies during conversion and
rechunking before assuming zero-copy access.

[Parquet page indexes](https://parquet.apache.org/docs/file-format/pageindex/)
can help skip irrelevant pages when the writer produces them and the reader
uses them. Parquet is a candidate for compact, infrequently read tables.
Compare cold and warm interval reads, individual read lookups, and disk
footprint before adding a second storage format.

### Validity and eviction

- Key every product by source version, index identity, contig, schema
  version, and computation version. For local files, consider canonical
  path, size, and modification time. Prefer an S3 object version when
  available. Treat a rewritten BAM as a new source because offsets can move.
- Include reference identity for mismatches and the precise read selection
  policy for measured coverage. Unfiltered geometry and packed CIGARs can
  survive a filter change. Distinguish an empty, completed tile from a miss.
- Write a new immutable file, validate it, atomically publish it, and then
  commit its catalog entry. Never overwrite a live mapping. Use a bounded
  disk budget and evict least recently used products after readers release
  them. Keep cache writes off the path to the first frame.

## Profiling evidence

The headless [GUI harness](../../../crates/tgv-gui/bench/render_bench.rs)
ran in a local debug build without a reference at 2.323 bases per pixel,
1,746 pixels wide, and 79 visible rows. First-frame times are individual
runs. Redraw times are medians of 12 warm draws. The harness omits text
rasterization. These measurements describe this setup only.

| HG002 track and chr20 center | Reads loaded | CIGAR operations | First frame | Median redraw |
|---|---:|---:|---:|---:|
| 300× at 32,000,000 | 19,609 | 20,952 | 480 ms | 17.1 ms |
| Haplotagged at 32,000,000 | 49 | 6,975 | 171 ms | 8.2 ms |
| 300× at 31,063,055 | 820,695 | 1,215,927 | 23.65 s | 69.7 ms |
| Haplotagged at 31,063,055 | 3,978 | 12,529,775 | 32.85 s | 261.0 ms |

The spike exposed two different costs. Short-read stacking took 14.73 s.
The haplotagged track spent 20.07 s preparing modifications, 6.18 s building
coverage, and a median 148 ms selecting CIGAR runs per redraw. Its packed
operations alone would occupy about 50 MB, compared with a measured peak
process footprint of about 5 GB for the full path.

A temporary experiment used heap-based stacking, skipped modification
preparation, and drew plain read bodies. Short-read stacking fell to 0.75 s.
Median redraws at the spike fell to 33.3 ms and 4.1 ms respectively. First
frames still took 9.59 s and 12.19 s because the experiment built the full
CIGAR tables and coverage. The trial changed several things together and
did not establish equivalent layout or annotation behavior.

## Suggested implementation order

1. Extend the scanner to publish geometry before building full tables.
   Measure the time to usable read bodies on both spike datasets.
2. Index reads by row and CIGAR ranges, compact empty display rows, and
   refine annotations only for visible reads. Compare depth and read
   selection against the full path, including deletions and long reads.
3. Persist measured coverage, then geometry and packed CIGARs. Measure
   warm revisits after a restart, tile boundaries, eviction, source
   replacement, and cancellation during a write before caching annotations.

## Current GUI coverage

The GUI draws a coarse overview from the BAI immediately, then refines it
with a background BAM scan at intermediate zoom. At close zoom, the normal
alignment load supplies base counts and read bodies. This experimental path
supports local and S3 BAMs. The TUI and CRAM tracks retain their existing
behavior.

### Choosing a representation

| Representation | When the GUI uses it | Meaning of the height |
|---|---|---|
| Amber | BAI available and no finer result covers the view | Compressed bytes per reference base, scaled to the visible maximum |
| Teal | A completed scan covers the whole visible interval | Mean aligned depth per pixel, with a numeric scale |
| Gray or allele colors | Full reads are ready at 4 bases per pixel or closer | Per-base counts or mean depth per pixel, with a numeric scale |

The thresholds govern new work. A cached scan can still be displayed while
zooming if it covers the view. Different tracks can finish at different times.
The GUI uses one representation across each track so relative byte density
and measured depth never share a scale.

[PixelScale](../../../crates/gv-viewer/src/viewport.rs) defines the full-read
cutoff. [The GUI worker](../../../crates/tgv-gui/src/worker.rs) publishes
frames, and [the coverage renderer](../../../crates/tgv-gui/src/rendering/coverage.rs)
selects the data for each pixel. During a predicted zoom into the full-read
range, the overview stays visible until the worker's frame also shows reads.

### Amber overview from the BAI

[BaiCoverage](../../../crates/gv-core/src/alignment/repository.rs) shares the
repository's in-memory BAI. The BAM header maps the track's contig name to
its reference ID and supplies the length. Rendering needs no further BAM I/O.

The BAI linear index gives the earliest overlapping alignment's virtual
offset for successive 16,384-base windows. Window index `i` covers
`i × 16,384 + 1` through `min((i + 1) × 16,384, contig length)`.
Use only the compressed BGZF block address from each virtual offset.
Subtracting packed virtual offsets would mix compressed and uncompressed units.

For each window, divide the difference between consecutive block addresses
by the window's length. For the last indexed window, use the reference end
offset from the metadata or the greatest chunk end if metadata is absent.
Weight each window's density by the number of bases it shares with the pixel.

An entire viewport inside one window can look flat. Repeated offsets can
produce a false trough followed by a spike, especially with long reads.
Compression ratio, read length, and tags also affect height. Amber has no
absolute depth scale and cannot reflect read filters.

### Teal coverage from CIGAR operations

[CoverageScan](../../../crates/gv-core/src/alignment/repository/scan.rs)
queries the BAI for merged chunks, seeks to their starts, decompresses BGZF
blocks, and reuses a noodles BAM record buffer. It reads the record bytes
but avoids constructing alignment tables, decoding base qualities, fetching
reference bases, calculating mismatches, and stacking reads.

The scanner skips unmapped records and records below the configured minimum
MAPQ. A missing MAPQ passes. It counts `M`, `=`, and `X` spans. Deletions and
reference skips advance the reference position without adding depth.
Insertions, clips, and padding add no reference depth.

For a scan starting at genomic position `s`, allocate a signed difference
array of length `span + 1`. For each aligned run clipped to the inclusive
interval `[a, b]`, increment offset `a - s` and decrement offset `b - s + 1`.
One pass accumulates depth and replaces each entry with the sum of depths
before that offset. The mean over a pixel spanning `[l, r]` is

```text
(cumulative[r - s + 1] - cumulative[l - s]) / (r - l + 1)
```

Each pixel needs two array lookups. The cache costs eight bytes per scanned
base plus one sentinel per track. The scan counts every qualifying run in
the requested interval. It does no read sampling.

### Scheduling and fallback

[CoverageCache](../../../crates/tgv-gui/src/worker/coverage.rs) schedules
scans above 4 and up to 256 bases per pixel, with a maximum requested span
of 524,288 bases. It extends each side by half the viewport half-width or
2,048 bases, whichever is larger. The budget applies to the sum of compressed
block address differences across the padded query's chunks, per track.

| Requested span before padding | Estimated compressed byte budget |
|---|---:|
| Up to 65,536 bases | 160 MiB |
| 65,537–524,288 bases | 32 MiB |

The larger allowance for narrow views lets the scanner resolve unusually
deep loci. These are experimental scheduling limits. Actual I/O depends on
block boundaries, read-ahead, and the storage backend.

Jobs wait 90 ms before reading. A changed request drops outstanding jobs.
The worker retains one completed interval per track for nearby pans and
zooms. Changing the contig or track registry clears the cache. If a scan
exceeds budget, fails, or is still pending, the GUI can draw the amber
overview. A partial scan never supplies depth for uncovered pixels.

### Full reads and differences between modes

[CoverageTable](../../../crates/gv-core/src/alignment/coverage.rs) derives
base counts from visible CIGAR runs. The default full-read view hides
duplicates and QC failures. The teal scan currently includes both and ignores
interactive filters. A change in depth at the transition can therefore reflect
different read sets. Vertical scrolling has no effect on depth. See
[empty rows in the read stack](read-stacking.md) for a case where many
contributing reads were outside the visible rows.

### Measurements on HG002 chromosome 20

These are individual local debug-build observations. Times cover the scan
after the scheduling delay and exclude painting. Each interval includes
26,545 bases after padding.

| Interval on chr20 | 300× BAM mean | Scan time | Haplotagged BAM mean | Scan time |
|---|---:|---:|---:|---:|
| 31,986,728–32,013,272 | 246.91× | 48 ms | 27.30× | 16 ms |
| 31,050,793–31,077,337 | 4,863.67× | 1,649 ms | 1,821.60× | 1,117 ms |

All four means agreed with `samtools depth` to rounding. For a comparison
with the scanner at minimum MAPQ zero, include secondary, duplicate, and
QC-failed records and retain zero-depth positions in the denominator.

```sh
for bam in test/output/HG002.GRCh38.{300x_chr20,haplotagged.chr20}.bam; do
  for interval in 31986728-32013272 31050793-31077337; do
    samtools depth -aa -g 0x700 -r "chr20:$interval" "$bam" |
      awk '{sum += $3} END {print NR, sum / NR}'
  done
done
```
