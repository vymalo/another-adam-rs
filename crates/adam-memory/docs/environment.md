# Environment

`MemoryError` implements `adam_error::Classify`; a caller decides from the class, never from the
variant. A refused text, a bound, an empty field, an address, or contradictory evidence is `Invalid`; a
full scope, problem, audience or evidence scope is `Rejected`; an unknown problem, attempt or lesson is `NotFound`; a file that does not
parse is `Corrupt`; a folder another process holds (`Locked`) is `Invalid`; a storage failure is `Transient` (ADR 0081 decision 12: an unreachable memory is
a transient tool error). `MemoryError::backend` is public **for adapters**: a driver failure maps to
`Backend`, whose class is `Transient`.

## Environment

None. The deployment chooses the folder and injects the scrubber; this crate reads no environment
variable.

## Tests

`cargo test -p adam-memory` (the cases are `#[tokio::test]`s) runs the conformance suite
[`si_memory_conformance!`](../../adam-memory-testkit/README.md) against `InProcessSiMemory` and against
`FolderSiMemory`, plus the folder's own cases:
