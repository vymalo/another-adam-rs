# adam-macros

The `#[tool]` attribute macro of adam-rs. **Use it through [`adam`](../adam/README.md)** (`adam::prelude::*`);
this crate is only the macro, and the code it generates refers to `::adam::__private` (or the crate named by
`#[tool(crate = ..)]`), so it does not compile without one of them.

## Parts

- [Layout](docs/layout.md)
- [Tests](docs/tests.md)
