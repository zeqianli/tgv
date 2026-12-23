# Empty rows in the read stack after zooming in

The GUI can show ten reads at a locus where seventeen reads overlap. The other
seven can be hundreds of rows below the first ten, even when the track has room
for all seventeen. The gap depends on which region TGV loaded before the user
zoomed in. The proposed fix below is still open.

## Reproducing the gap

Use `test/output/HG002.GRCh38.haplotagged.chr20.bam` with the default read
order, unpaired display, and the track scrolled to the top. All genomic
intervals below are one-based and inclusive. Row indexes are zero-based.

1. Start with a fresh alignment cache. Center the view at chr20:31,082,473
   with a half-width of 2,147 bases. The viewer triples the half-width for
   alignment loads. Check the debug log for chr20:31,076,032–31,088,914.
2. Zoom in to chr20:31,082,512–31,082,540 without reloading the alignments.
   The 29-base view is centered on 31,082,526.
3. Compare the rows crossing the center with those obtained by loading only
   the 29-base interval. A fresh, narrow load can hide the problem.

Replaying the default stacking algorithm in BAM order gave these results.

| Loaded interval | Records | Stack height | Row indexes crossing 31,082,526 |
|---|---:|---:|---|
| Padded, 12,883 bases | 496 | 474 | 0–9, 279, 280, 343, 431, 454, 459, 465 |
| Exact, 29 bases | 17 | 17 | 0–16 |

The first ten reads occupy consecutive rows. To see the eleventh read in the
padded layout, the user has to scroll to row 279. The MCP query tables can
verify the reads and their CIGAR operations, but a region query alone cannot
reconstruct the GUI's cached row assignments.

## Separating read count from base depth

Seventeen alignments span the center, but only sixteen contribute a base there.
One read deletes 31,082,525 and another deletes 31,082,525–31,082,529.
The GUI draws a line through a deletion. The coverage calculation counts only
aligned bases.

| chr20 positions | Spanning reads | Aligned bases per position |
|---|---:|---:|
| 31,082,512–31,082,524 | 17 | 17 |
| 31,082,525 | 17 | 15 |
| 31,082,526–31,082,529 | 17 | 16 |
| 31,082,530–31,082,540 | 17 | 17 |

TGV's coverage agreed with `samtools depth` at every position in the wider
interval chr20:31,082,437–31,082,611. The command includes secondary reads
to match TGV's default visibility rules.

```sh
samtools depth -aa -g 0x100 -r chr20:31082437-31082611 \
  test/output/HG002.GRCh38.haplotagged.chr20.bam
```

## Why the gaps persist

[CachePolicy::VIEWER](../../../crates/gv-core/src/state.rs) retains reads on
both sides of the viewport so nearby pans and zooms can reuse the load.
[The read table](../../../crates/gv-core/src/alignment/tables.rs) extends each
alignment's bounds by its leading and trailing soft clips.
[The default stacker](../../../crates/gv-core/src/alignment/alignment.rs)
places visible reads into the first available row with a three-base gap,
using [TrackBounds](../../../crates/gv-core/src/stacking.rs).

The left edge of this load intersects a much deeper pileup. Reads that reach
the current viewport acquired high row indexes while lower rows were occupied.
[AlignmentScene](../../../crates/gv-viewer/src/prepare/alignment.rs) selects
reads by both genomic bounds and the requested vertical row range. Zooming
in removes the earlier pileup from view but leaves its row assignments intact.
[Coverage](progressive-coverage.md) includes qualifying reads at every vertical
offset, including those below the screen.

## Proposed fix

Compact the occupied rows for the viewport while retaining the cached
assignments. For the example above, display row 10 would refer to cached row
279. This preserves the order of the remaining rows and avoids another BAM
query.

- Select occupied rows across the entire horizontal viewport before applying
  vertical scrolling. Use the same bounds, visibility, and paired-read rules
  as the scene, including visible soft clips and mate connectors.
- Keep an ordered mapping from display rows to cached rows. Use it for track
  height, scroll limits, drawing, hit testing, hover, and selection. Read IDs
  and CIGAR operation indexes stay unchanged.
- Recompute the mapping when the visible interval, loaded reads, filters,
  sort order, or pairing mode changes. Keep the current top row in view when
  possible, and clamp the scroll position when the stack shrinks.

Compaction can move a read vertically when another row enters or leaves the
viewport. Check slow pans in both directions, a nonzero scroll offset, and
paired and sorted views. At the example locus, a track tall enough for 17
rows should show all 17 reads, preserve both deletion lines, and report the
same depth before and after compaction.
