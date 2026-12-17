# Reference sequence colors across zoom levels

Keep the reference row visible from individual bases to whole contigs. Each
display sample represents the nucleotide composition under one GUI pixel or
half a terminal cell. Warm colors indicate AT enrichment, cool colors indicate
GC enrichment, and dark gray identifies unknown sequence.

**The same A, T, C, G, and N proportions must produce the same RGB at every
zoom.** Sum nucleotide weights across the display sample, then apply the color
function once. Averaging rendered colors would lose information because the
function is nonlinear. Panning and zooming change the genomic intervals being
displayed and may change the resolution of the source data.

## Map the viewport to display samples

Genomic positions are one-based, and genomic intervals include both endpoints.
For fractional coverage, place the left edge of base `p` at `p` and its center
at `p + 0.5`. A display sample with left edge `L` and width `d` in bases gives
base `p` this weight on exact sequence data.

```text
weight(p) = max(0, min(L + d, p + 1) - max(L, p))
```

Clip to the contig. Ignore case, and count every symbol outside A, T, C, and G
as N. Unloaded sequence contributes no weight. Leave a sample with no data
unpainted so a loading gap remains distinct from a run of Ns.

### GUI

At one or more logical pixels per base, draw each base in its palette color.
Show the letter at seven or more pixels per base. Otherwise, for each logical
pixel column starting at horizontal coordinate `x`, use the following mapping.
Start at the track's left edge and advance by one pixel at a time.

```text
center = track_left + track_width / 2 + pan_offset
L = focus_position + 0.5 + (x - center) * bases_per_pixel
d = min(1, track_right - x) * bases_per_pixel
```

Preserve fractional edges through aggregation, including the last partial
pixel. At 16 bases per pixel, each full column represents 16 bases of weight.

### TUI

At one base per cell, show its letter on the base color. At two or more bases
per cell, draw `▌` with the left half as foreground and the right half as
background. For zero-based column index `j` and `z` bases per cell, the halves
start at `region_start + j * z` and `region_start + j * z + z / 2`. Each has
width `z / 2` using real division.

At 2× each half shows one base. At 3× the two halves split the middle base
equally. At 16× each half represents eight bases.

## Convert nucleotide weights to color

Use the following sRGB colors for individual bases and for the blend. Use
`#111827` for letters on called bases and `#E5E5E5` on unknown bases.

| Base | Color | RGB |
| --- | --- | --- |
| A | `#DC6868` | 220, 104, 104 |
| T | `#F0C473` | 240, 196, 115 |
| C | `#61E191` | 97, 225, 145 |
| G | `#35BAE8` | 53, 186, 232 |
| N | `#606873` | 96, 104, 115 |

Let `a, t, c, g, n` be the accumulated nonnegative weights. If only N has
weight, return the N color. Otherwise, compute GC bias and both within-pair
differences using **all called bases** as the common denominator.

```text
AT = a + t
GC = g + c
K  = AT + GC
D  = (GC - AT) / K
X  = (a - t) / K
Y  = (g - c) / K
```

The GC fraction among called bases is `(1 + D) / 2`. Interpolate between these
rose-to-teal stops in order, starting at index zero.

| GC | 30% | 35% | 40% | 45% | 50% | 55% | 60% | 65% | 70% |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| sRGB | `#E68589` | `#D88E90` | `#C89797` | `#B79E9E` | `#A5A5A5` | `#90ABAC` | `#77B1B3` | `#57B7B9` | `#16BCC0` |

Only the ramp position saturates outside 30–70% GC. The two differences still
pull the color toward the more abundant member of each pair. Blend N last,
in proportion to its share of the entire sample. Compute each channel in
double precision on the encoded sRGB scale from 0 to 255. Round only the final
result to the nearest integer, with ties rounded up.

```text
step = clamp(4 + 10 * D, 0, 8)
i = min(floor(step), 7)
f = step - i
ramp = (1 - f) * stop[i] + f * stop[i + 1]

at_color = A if X >= 0 else T
gc_color = G if Y >= 0 else C
w_at = abs(D) * abs(X)
w_gc = abs(D) * abs(Y)
w_ramp = 1 - (w_at + w_gc)
called = w_ramp * ramp + w_at * at_color + w_gc * gc_color

u = n / (K + n)
rgb = round((1 - u) * called + u * N)
```

Since `abs(X) + abs(Y) <= 1`, all three called-color weights are nonnegative
and sum to one. At exactly 50% GC, both pair weights vanish. This deliberately
makes every balanced called mixture neutral, even AAGG or TTCC. Away from
50%, two intervals with the same GC fraction can have different colors.
A pure run of any one base recovers its individual color.

## Obtain composition at bounded cost

Use exact sequence through two bases per pixel or terminal cell. Farther out,
choose a resolution from the nominal viewport before adding any prefetch
margin. Clamp the focus to the contig before planning the request. For contig
length `M` and focus position `P`, use the following quantities.

| Quantity | GUI | TUI |
| --- | --- | --- |
| Half-width `H` in bases | `round(track_width * bases_per_pixel / 2)` | `floor(columns * z / 2)` |
| Display sample count `S` | `ceil(track_width)` | `2 * columns` |

The visible interval runs from `max(1, P - H)` through `min(M, P + H)`.
Use `V = min(M, 2 * H + 1)` for resolution selection so clipping at an edge
does not change it.

| Source | Exact through `V` | Visible bin budget `B` when sampling | Bases sampled per bin |
| --- | ---: | --- | ---: |
| Local indexed FASTA or 2bit | 1,048,576 | `clamp(3 * S, 2, 4096)` | 128 |
| Remote UCSC | 524,288 | 6 | 4,096 |

Use bin width `W = 256` in exact mode. Above the exact limit, use the smallest
power of two at least `ceil(V / (B - 1))`. The spare bin accounts for alignment.
Anchor bins at the start of the contig. Bin index `i` starts at `s = i * W + 1`
and ends at `min((i + 1) * W, M)`, with actual length `b`.

**Exact bins.** Count every base. Keep the sequence for partial overlaps so
fractional edges use the actual bases. Use the counts directly for full bins.
Batch adjacent uncached reads up to 65,536 bases locally or 524,288 remotely.

**Sampled bins.** Read one contiguous block of length `m`, the smaller of
`b` and the source's sample size. Choose its offset deterministically using
the zero-based contig index `k`. Use unsigned arithmetic and retain the full
128-bit product when computing the offset.

```text
h = ((s XOR W XOR k) * 0x9e3779b97f4a7c15) mod 2^64
offset = floor(h * (b - m + 1) / 2^64)
first = s + offset
last = first + m - 1
```

Scale the block's five counts by `b / m` to estimate the bin totals. For an
overlap of length `q`, contribute `q / b` of those totals. Sum contributions
from all intersecting bins before computing RGB. The estimated weights sum
to the covered length, including for the shorter final bin.

A block can miss a local repeat or a boundary between called bases and Ns.
Changing bin width can therefore change the estimate for the same locus.
Use estimates only for the reference row. Base queries and alignment
comparisons require exact sequence.

## Panning and data availability

- Derive each frame from the current viewport, palette, and available sequence
  data. Reuse bins only for the same reference, contig, bin width, and aligned
  position. Never derive new bins from a previous frame's colors.
- Expand the visible interval to whole bins. Prefetch `F = ceil(V / W)` bins on
  each side, except for remote sampled views, which use one bin per side.
  Clip all windows to the contig.
- Expand the original visible interval by `floor(F * W / 2)` bases on each
  side to define the refill threshold. Skip a new request while the current
  or pending window covers that interval at the required resolution. In exact
  mode, existing raw sequence covering that interval also suffices.
- On a refill, retain overlapping bins at the same resolution. Load missing
  visible data first, then the margins. Coalesce requests, cancel superseded
  work, and debounce remote loads by 150 ms. Publish immutable results only
  for the active request and redraw when they arrive.
- Prefer available composition data for a display sample. Fall back to exact
  sequence covering the entire sample on the same contig. A jump outside
  loaded data can leave areas temporarily blank. Once loaded, returning to
  the same viewport must reproduce the same colors regardless of pan history.

## Reproduction checks

| Input | Expected result |
| --- | --- |
| `ATCG`, `AAGG`, or `TTCC` | Neutral `#A5A5A5` |
| `NNNN` | Unknown `#606873` |
| `ATCGNNNN` | Half neutral and half unknown, `#83878C` |
| `AAATTCGG` | `D = -0.25`, `X = Y = 0.125`, both pair weights `0.03125`, and RGB `#CC9295` |
| Any whole number of exact repeats of `AAATTCGG` in one sample | The same `#CC9295` |
| `ATG` in a 3× TUI cell | Left weights A = 1 and T = 0.5, right weights T = 0.5 and G = 1 |
| Two adjacent 8-base GUI pixels and one 16× TUI cell covering the same exact bases | The pixel colors match the corresponding half-cell colors |

For a sampling check, take a local reference on contig index zero, a GUI width
of 1,500 pixels, and 1,024 bases per pixel. With a contig long enough to fit
the view, `V = 1,536,001`, `B = 4,096`, and `W = 512`. The first two bins
sample positions 20–147 and 750–877, respectively. If the first block is all
A and the second all G, a pixel covering positions 1–1,024 has estimated
weights of 512 A and 512 G. Its color is neutral `#A5A5A5`.
