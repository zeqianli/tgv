**Request (`query`)**

```json
{
  "region": {
    "contig": "chr20",
    "start": 2652650,
    "end": 2652750
  },
  "sql": "SELECT v.start, v.reference, v.alternate, allele_at(c.op, v.start) AS allele, count(*) AS reads, round(avg(qual_at(c.op, v.start)), 1) AS mean_bq, round(avg(r.mapq), 1) AS mean_mapq FROM variants v JOIN cigar_ops c ON c.ref_start <= v.start AND c.ref_end >= v.start JOIN reads r ON c.track_id = r.track_id AND c.read_id = r.read_id WHERE c.kind IN ('M', '=', 'X', 'D') AND NOT r.duplicate AND NOT r.secondary AND NOT r.supplementary GROUP BY 1, 2, 3, 4 ORDER BY v.start, reads DESC",
  "limit": 20
}
```

**Response**

```json
{
  "region": {
    "contig": "chr20",
    "end": 2652750,
    "start": 2652650
  },
  "columns": [
    {"dtype": "i64", "name": "start"},
    {"dtype": "str", "name": "reference"},
    {"dtype": "list[str]", "name": "alternate"},
    {"dtype": "str", "name": "allele"},
    {"dtype": "u32", "name": "reads"},
    {"dtype": "f64", "name": "mean_bq"},
    {"dtype": "f64", "name": "mean_mapq"}
  ],
  "rows": [
    [2652679, "GGGGCGC", ["G"], "G", 245, 33.3, 70.0],
    [2652732, "A", ["AGAGCCTGGGCCT"], "A", 235, 34.3, 70.0],
    [2652732, "A", ["AGAGCCTGGGCCT"], "G", 1, 5.0, 70.0],
    [2652734, "G", ["A"], "A", 156, 33.8, 70.0],
    [2652734, "G", ["A"], "G", 99, 33.8, 70.0]
  ],
  "row_count": 5,
  "truncated": false,
  "warnings": []
}
```
