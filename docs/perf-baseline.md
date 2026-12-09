# Performance baseline

Not measured.

No Immich v3.4.2 server and no Lightbox process were timed in this workspace. There is no idle RSS, timeline p95, upload throughput, thumbnail throughput, or cold-start number to record.

The targets in `PLAN.md` (idle RSS ≤ 25% of upstream, timeline p95 ≤ 50%, upload and thumbnail throughput ≥ upstream, cold start under 1 second excluding migrations) are unmet because the comparison was not run.

Re-run on one machine, same library, same disk:

| Measurement | Upstream v3.4.2 | Notes |
|---|---|---|
| Idle RSS | | After ping is healthy, before a client connects |
| Timeline p95 | | First page of a large library, `GET /api/timeline/bucket` |
| Upload throughput | | 1,000 JPEGs |
| Thumbnail throughput | | Same corpus, metadata then thumbnail jobs |
| Cold start to healthy | | Process start until `GET /api/server/ping` returns |

Write the numbers here before treating Phase 0's exit criteria as met.
