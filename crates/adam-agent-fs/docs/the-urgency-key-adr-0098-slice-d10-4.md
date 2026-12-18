# The `urgency:` key (ADR 0098, slice D10) (4)

Options: `.optional()` (no `agent/` is fine: `AGENTS` is empty), `.strict()` (warnings fail the
build), `.name(n)` (the root agent's name when its frontmatter has none; default `CARGO_PKG_NAME`),
`.crate_path(p)` (how the generated code names this crate; default `::adam::agent_fs`, use
`::adam_agent_fs` when the crate depends on this one directly), and `.root(dir)` / `.out_dir(dir)`
(default `CARGO_MANIFEST_DIR` / `OUT_DIR`; tests set them). `.emit_to(&mut writer)` sends the
directives to a writer, and `.generate()` returns the source, the manifest JSON, the findings and the
watch list without printing or writing anything. `BuildError`'s `Debug` prints its message, so
`fn main() -> Result<(), BuildError>` gives cargo one readable line.

What is in the generated file:
