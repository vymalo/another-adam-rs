# The schema, `print` and the examples (slice C3)

`schema::generate` builds the schema from the table, so it is never written by hand: nested objects from the dotted keys,
a type from the `Kind`, the built-in `default`, `additionalProperties: false` at every level, and `x-adam-env` (the
variable that overrides the key). A number or a flag may also be a `${...}` string. A key that is a string takes a string,
so `retention.days` is `"90"`. A secret key takes a string that holds a reference (its `pattern`), and a URL key says that
a password in it is a reference. The one thing a table does not hold is the sentence of meaning: the caller passes it
(`Options::describe`; the binaries' tests read it from `docs/reference/environment.md`).

The reference page has parts in `docs/reference/environment/`. `testkit::reference_page` reads the page and its parts
as one text, in order, for the binaries' tests.

A file may carry a top-level `$schema` string, which names its schema and sets nothing; a YAML file names it in a
`# yaml-language-server: $schema=...` comment.
