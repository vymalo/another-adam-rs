# The stronger tests (feature `stronger`) (2)

| Port | Model | Property macro | Race macro |
|---|---|---|---|
| `Memory` (L2) | `stronger::lessons::Model` | `memory_properties!(make[, available])` | `memory_races!(make[, available])` |
| `SiMemory` (L1) | `stronger::problems::Model` | `si_memory_properties!(make[, available])` | `si_memory_races!(make[, available])` |
| `Evidence` | `stronger::evidence::Model` | `evidence_properties!(make[, available])` | `evidence_races!(make[, available])` |
