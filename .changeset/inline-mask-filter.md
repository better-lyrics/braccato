---
"@braccato/core": patch
---

Reduce CPU and GPU work on blurred text by reading small groups of mask pixels directly. HDR, sampled weight blends and larger filters keep their existing rendering paths.
