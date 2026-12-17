| Argument | Description |
|---|---|
| `[files]...` | Input files |
| `-r`, `--region <REGION>` | Starting region. Supported formats: [chr]:[pos] (for example, 12:25398142) or [gene] (for example, TP53). When omitted, tgv selects a default starting region |
| `-g`, `--reference <REFERENCE>` | Reference genome. Defaults to hg38 when omitted and no session is resumed. tgv supports all UCSC assemblies and accessions. See `tgv list` or `tgv list --all`. Custom FASTA and 2bit reference files are also supported |
| `--no-reference` | Do not display the reference genome. Requires at least one input file |
| `--offline` | Always use local resources |
| `--online` | Always use online resources (for example, the UCSC database or API) |
| `--debug` | Debug mode |
| `--host <HOST>` | Choose the UCSC host. Defaults to auto when not specified<br>Possible values: `us`, `eu`, `auto` |
| `--cache-dir <CACHE_DIR>` | Cache directory. Defaults to ~/.tgv when not specified |
| `--phred <PHRED>` | Base-quality encoding of the alignment files: 33 (Phred+33, the BAM standard) or 64 (Phred+64, from old Illumina FASTQ). Defaults to auto, which assumes 33 unless the first loaded reads with qualities hold a score above the Phred+33 maximum, Q93<br>Possible values:<br>`auto`: Assume Phred+33, unless the first loaded records with qualities hold a byte above Q93<br>`33`: Stored bytes are Phred scores (Phred+33)<br>`64`: Stored bytes are Phred scores plus 31 (Phred+64) |
| `--min-mapq <MAPQ>` | Minimum mapping quality (MAPQ) for alignment files |
| `--resume <RESUME>` | Resume a saved session: a name in `~/.tgv/sessions/` or a path to a session TOML file |
