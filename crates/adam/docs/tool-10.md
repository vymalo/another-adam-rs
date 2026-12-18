# `#[tool]` (10)

```rust,ignore
// src/main.rs
adam::include_agent!(); // AGENTS, AGENT (for agent/) and PACKAGE, all `'static`

fn main() {
    println!("{} {}", AGENT.name, AGENT.digest);      // the digest identifies these exact files
    println!("{}", AGENT.instructions.body);          // the prompt, no parsing at startup
    for skill in AGENT.skills {                       // the catalog
        println!("{}: {}", skill.name, skill.description);
    }
}
```

`AGENT` is a `&'static` [`adam::agent_fs::EmbeddedAgent`](../../adam-agent-fs/docs/the-urgency-key-adr-0098-slice-d10.md#embedding-at-build-time).
`PACKAGE` is an `EmbeddedPackage`, a `ManifestSource` like `adam::agent_fs::Dir`, so the same
`Package` can come from the binary or from a directory at run time and the two compared. The macro
is `include!(concat!(env!("OUT_DIR"), "/adam_agent.rs"))` and nothing else; it needs the build
script and a crate that depends on `adam` (the generated code names `::adam::agent_fs`; use
`.crate_path("::adam_agent_fs")` when it depends on `adam-agent-fs` directly).
[`adam-agent-fixture`](../../adam-agent-fixture/README.md) is a complete example with tests.

### Compile errors

The macro checks what it can and says so where you wrote it:
