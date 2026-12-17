| Search | Action | Examples |
|---|---|---|
| `/<position>` | Go to a position on the current contig. | `/1000` |
| `/<contig>:<position>` | Go to a position on a named contig. | `/17:7572659` |
| `/<start>-<end>` | Fit a region on the current contig. | `/1000-2000` |
| `/<contig>:<start>-<end>` | Fit a region on a named contig. | `/chr1:1,000-2,000` |
| `/<gene>` | Go to a gene. | `/KRAS` |
| `/<accession>:<expression>` | Go to a position using an HGVS-style expression. Requires local HGVS data. | `/NM_004985.5:c.35G>A`<br>`/NC_000012.12:g.25245350`<br>`/KRAS:c.35`<br>`/KRAS:p.12_13` |
