# The `urgency:` key (ADR 0098, slice D10) (5)

* Prompts, skill bodies, schedule prompts, command templates and `instructions/*.md` are raw string literals, already
  normalised (frontmatter removed, LF endings, trimmed): no parsing at startup.
* The frontmatter is JSON, read back by `EmbeddedAgent::frontmatter()` into the same
  `AgentFrontmatter` the directory path uses, so there is no second schema.
* `mcp.json` is `include_str!` of the file (placeholders unexpanded, no secret can be in the build).
* Skill resources are `include_bytes!` of the file, up to 1 MiB per skill (`SKILL_RESOURCE_LIMIT`); over that is a build error. `ManifestSource::read_resource` serves their bytes from either source (`adam-assembly` reads them for `read_skill_file`).
* Every agent, at every depth of subagents, carries its `digest`.

The generated code is plain `'static` data, so it is const-evaluated and costs nothing at startup.
Build script and runtime must use the same version of this crate (they do when both come from the
workspace or from `adam`), because the generated code fills the public fields of the `Embedded*`
types.
