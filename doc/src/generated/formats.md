<div class="format-tables">

### Alignments

| Extensions | Remote | Description |
|---|---|---|
| `.bam` | S3 | Requires `.bai` index. |
| `.cram` |  | Requires `.crai` index.<br>tgv decodes CRAM records with its own reference. |

### Variants

| Extensions | Remote | Description |
|---|---|---|
| `.vcf` | S3 |  |
| `.vcf.gz`, `.vcf.bgz` | S3 | Optional `.tbi` or `.csi` index.<br>Ensure that large files are indexed to avoid slow down. |
| `.bcf` | S3 | Requires `.csi` index.<br>Ensure that large files are indexed to avoid slow down. |

### BED

| Extensions | Remote | Description |
|---|---|---|
| `.bed` | S3 | Editable. |
| `.bed.gz` | S3 | Optional `.tbi` or `.csi` index.<br>Editable when unindexed.<br>Ensure that large files are indexed to avoid slow down. |
| `.bb`, `.bigbed` |  |  |

### Continuous

| Extensions | Remote | Description |
|---|---|---|
| `.bw`, `.bigwig` |  |  |
| `.bedgraph`, `.bdg`, `.bg` |  |  |
| `.bedgraph.gz` |  | Optional `.tbi` or `.csi` index. |
| `.wig`, `.wiggle` |  |  |

### Reference

| Extensions | Remote | Description |
|---|---|---|
| `.fa`, `.fasta`, `.fa.gz`, `.fasta.gz`, `.fna`, `.fna.gz` |  | Requires `.fai` index. |
| `.2bit` |  |  |

</div>
