# Run-time folders (no feature) (3)

```mermaid
sequenceDiagram
  participant P as process (main)
  participant F as AgentFolder::load
  participant D as Dir (adam-agent-fs)
  P->>P: agent_dir_from_env()
  alt ADAM_AGENT_DIR is set
    P->>F: load(path)
    F->>D: Dir::new(project_root(path)).load()
    D-->>F: Report: package and diagnostics
    F->>F: into_package(Lenient): an error is Error::Manifest
    F->>F: exactly one agent, else Error::NotOneAgent
    F->>D: digest(manifest), resources_from(dir)
    F-->>P: AgentFolder { root, def, warnings, digest }
  else unset or blank
    P->>P: AgentDef::from_manifest(AGENT)
  end
  P->>P: def.var(..).bind(tools).model(..): what the files and the code disagree on fails here
```

```mermaid
stateDiagram-v2
  [*] --> Unset
  Unset --> Embedded: ADAM_AGENT_DIR unset or blank
  Unset --> Reading: ADAM_AGENT_DIR names a path
  Reading --> Folder: one agent, no error
  Reading --> Refused: not found, an error in the files, or not exactly one agent
  Embedded --> [*]: the process binds and serves it
  Folder --> [*]: the process binds and serves it
  Refused --> [*]: the process does not start
```
