# adam-budget

The resource budget and the admission port of adam-rs: what a process may use at once, and the
permit that gives a share back. A pure crate: no I/O, no async of its own (a trait method is
`async`, and it performs no I/O), no clock of the wall.

## Parts

- [What is in it](docs/what-is-in-it.md), [more](docs/what-is-in-it-2.md), [more](docs/what-is-in-it-3.md), [more](docs/what-is-in-it-4.md)
- [Sizes and shares, The two rules a caller relies on](docs/sizes-and-shares.md)
- [Implementations, Tests](docs/implementations.md), [more](docs/implementations-2.md)
