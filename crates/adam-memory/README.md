# adam-memory

The two memories of adam-rs.

- **L1**: the self-improvement memory beside the agent (problems, attempts, observations). Its only adapter is a folder of plain files.
- **L2**, `Memory`: lessons that held across L1 scopes, shared over the network, keyed by audience within a configured scope.

ADR 0081 (decisions 2 to 5, 10) and ADR 0093 (`Evidence`, promotion rule, `Reviewer`).

- [Bounds](docs/bounds.md) and [forgetting](docs/forgetting.md): what each store holds, and what deletion means.
- [Scrubbing and refusal](docs/scrubbing.md): what a text may say.
- [Tests](docs/tests.md) and [the stronger suites](docs/stronger.md).

## Errors

`MemoryError` implements `Classify`. Callers decide from the class.

| Class | Cases |
|---|---|
| `Invalid` | a refused text, bound, empty field or address; contradictory evidence; a `Locked` folder |
| `Rejected` | a full scope, problem, audience or evidence scope |
| `NotFound` | an unknown problem, attempt or lesson |
| `Corrupt` | a file that does not parse |
| `Transient` | a storage failure (decision 12) |

Adapters map a driver failure with the public `MemoryError::backend` (`Transient`).

## Environment

None. The deployment gives the folder and scrubber.

`adam-llm-agent` depends on this crate (the `si_recall` and `si_record` tools), never the reverse. The redaction marker is a constant here, and a test in `adam-llm-agent` asserts it equals `REDACTED_MARKER`.

Older sections: [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory/README.md).
