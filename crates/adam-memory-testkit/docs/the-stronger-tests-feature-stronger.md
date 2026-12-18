# The stronger tests (feature `stronger`)

`EvidencePlan::default()` injects the same scrubber with `EvidenceLimits::default()` except
`records_per_scope`, which is 32 so the bound case fills a scope in a few writes. `at(ms)` is an instant `ms`
milliseconds after the epoch, and `evidence_draft(&audience, l1_scope, root_cause)` a valid draft (five successes
from five runs and three conversations, three successful last outcomes, observed between `at(1_000)` and
`at(2_000)`, with a remedy).

## The stronger tests (feature `stronger`)

Behind the cargo feature `stronger` (off by default: a pull request builds none of it) the testkit holds the property and
race suites of ADR 0095, slice T6, for the three ports. They are in `adam_memory_testkit::stronger`; the commands are
`cargo xtask ci stronger --only memory` (and `redis`, `postgres`, `mongodb`, which add their adapters' memory suites).
