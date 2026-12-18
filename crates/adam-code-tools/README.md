# adam-code-tools

The file and command tools of an adam-rs agent, as a library
(ADR 0047, decision 7). They move here
from [`adam-coder`](../../crates/adam-coder/README.md) in steps, behind a `CodeWorkspace` port that the coder
implements over its worktrees and a host can implement over a person's own directory (slice 7).

## Parts

- [Where it sits](docs/where-it-sits.md), [more](docs/where-it-sits-2.md)
- [Breaking changes](docs/breaking-changes.md), [more](docs/breaking-changes-2.md)
- [The process pool and the OS limits](docs/the-process-pool-and-the-os-limits.md), [more](docs/the-process-pool-and-the-os-limits-2.md)
- [Features, Tests](docs/features.md), [more](docs/features-2.md), [more](docs/features-3.md), [more](docs/features-4.md)
- [See also, The step of a command that did not pass](docs/see-also.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-code-tools/README.md).
