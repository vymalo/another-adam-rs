# The `urgency:` key (ADR 0098, slice D10) (7)

Reading the same files at run time (the `dev` feature of `adam-assembly`, slice S10, which also reloads them
when they change) is `Dir::new(root).load()`:
both give a `Package`, and the two are equal for the same files, which the tests assert.
`Dir::digest(&manifest)` and `EmbeddedAgent::digest` are equal too.
