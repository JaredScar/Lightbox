# Performance results

Not measured. `docs/perf-baseline.md` has no upstream numbers, so there is nothing to compare and no chart.

When both sides have been timed on the same box, fill this table:

| Measurement | Upstream | Lightbox | Ratio | Target |
|---|---|---|---|---|
| Idle RSS | | | | ≤ 0.25× |
| Timeline p95 | | | | ≤ 0.50× |
| Upload throughput | | | | ≥ 1× |
| Thumbnail throughput | | | | ≥ 1× |
| Cold start | | | | < 1 s |

Thumbnail throughput will not be comparable to upstream until encoding uses libvips. The current encoder is the `image` crate. See `docs/compat-matrix.md`.
