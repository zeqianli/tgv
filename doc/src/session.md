# Session files (experimental feature)

## Example

```toml
version = 2
locus = "chr1:925952"
genome = "hg38"
ucsc_host = "us"
zoom = 1

[[tracks]]
path = "/data/sample.bam"

[[tracks]]
path = "/data/variants.vcf.gz"

[[tracks]]
path = "/data/annotations.bed"
```

## Starting and saving sessions

`tgv ... --resume <name>` or `tgv ... --resume <path.toml>` loads session files. Session files overwrites CLI arguments. Named sessions are stored at `~/.tgv/sessions/<name>.toml`.


In the app, `:ws <name>` or `:ws <path.toml>` saves the session
