# Write an agent: remote subagents and references

Part of [subagents](subagents.md).

* **A remote subagent** is a file with `a2a: <agent-card URL>`, started like a subagent. Its token is the
  environment's (`auth: bearer:VAR`). Plain `http` to a cluster service needs `A2A_ALLOW_INSECURE_REMOTES=true`. One
  declared in `subagents/researcher/subagents/` is that subagent's. A file in its answer reaches the parent as a line;
  `files: true` has no effect.
* **References** (`references:` in the root's frontmatter) are repositories the **coder** reads beside its own and
  never writes: `name`, `url`, optional `branch` and `description`. `adam-agent` does not serve them (one warning).
  See [agent files](../../reference/agent-files.md).
* **Adam's subagents share the root run's workspace**: `crates/adam-coder/agent/subagents/` has two read-only ones,
  `explorer` and `reviewer`.
