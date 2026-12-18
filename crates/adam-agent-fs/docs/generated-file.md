# Options and the generated file

Options: `.optional()` (no `agent/` is fine), `.strict()`, `.name(n)` (root name when the frontmatter has
none; default `CARGO_PKG_NAME`), `.crate_path(p)` (default `::adam::agent_fs`; use `::adam_agent_fs` when
depending on this crate directly), `.root(dir)` and `.out_dir(dir)` (for tests). `.emit_to(&mut writer)` and
`.generate()` return the output without printing.

The generated file is `'static` data, free at startup. Prompts, skill bodies, schedule prompts and command
templates are normalised raw strings (no frontmatter, LF, trimmed); frontmatter is JSON read back into the same
`AgentFrontmatter`; `mcp.json` is `include_str!`ed unexpanded; skill resources are `include_bytes!`ed up to
1 MiB each (`SKILL_RESOURCE_LIMIT`, else a build error). Every agent carries its `digest`. Build script and
runtime must use the same version of this crate.
