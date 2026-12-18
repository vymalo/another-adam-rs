# adam-service

The A2A service shared by every agent binary: the run store chosen from `DATABASE_URL`
(PostgreSQL, MongoDB or SQLite), the runtime and its workers, the A2A router, cross-process
notifications where the store has them, the process's common configuration and its exit codes.
`adam-agent` is a composition of this crate and the agent it serves, in one of two profiles (`chat`, and `coder` from `adam-coder`; the `Profile` type and its two shared rules live in `profile`, ADR 0109); what
differs between them (the tools, the files, the credentials) stays in the binary.

## Parts

- [Where it sits, Images](docs/where-it-sits.md), [more](docs/where-it-sits-2.md), [more](docs/where-it-sits-3.md), [more](docs/where-it-sits-4.md), [more](docs/where-it-sits-5.md), [more](docs/where-it-sits-6.md), [more](docs/where-it-sits-7.md), [more](docs/where-it-sits-8.md)
- [The process, The process](docs/the-process.md), [more](docs/the-process-2.md), [more](docs/the-process-3.md), [more](docs/the-process-4.md), [more](docs/the-process-5.md)
- [Exit codes](docs/exit-codes.md), [more](docs/exit-codes-2.md)
- [Features, Who the person is (`PERSON_*`), The process's own leaf (ADR 0109)](docs/features.md), [more](docs/features-2.md)
- [The shared table and the start (ADR 0099)](docs/the-shared-table-and-the-start-adr-0099.md), [more](docs/the-shared-table-and-the-start-adr-0099-2.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md).
