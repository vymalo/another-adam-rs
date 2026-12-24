# Layout

```text
my-agent/                       # a normal Cargo package
├── Cargo.toml                  # features = ["macros"]; build-dep adam-agent-fs
├── build.rs                    # adam_agent_fs::build("agent").emit()?;
├── agent/
│   ├── instructions.md         # frontmatter (optional) + system prompt
│   ├── instructions/           # more .md, appended in filename order
│   ├── skills/
│   │   ├── release-notes/SKILL.md   # Agent Skills spec (+ scripts/ references/ assets/)
│   │   └── triage.md                # flat skill, name = file stem
│   ├── subagents/
│   │   ├── reviewer.md              # or reviewer.agent.md
│   │   ├── researcher/instructions.md  # directory form: own skills/, mcp.json, subagents/
│   │   ├── billing.md               # `a2a: <agent-card URL>` makes it remote
│   │   └── compaction.md            # no subagent: how this agent's history is summarised
│   ├── commands/review.md      # prompt template, `/review ...`
│   ├── modes/build.md          # a mode a person picks per message (`agent-mode/v1`, ADR 0039)
│   ├── modes/plan.md           # own prompt and `tools:`; the tier caps it
│   ├── mcp.json                # {"mcpServers": {...}}; secrets only as ${VAR}
│   └── schedules/daily.md      # frontmatter `cron:`, `at:` or `after:`; body = prompt (ADR 0060)
└── src/
    ├── main.rs                 # adam::include_agent!(); compose and serve
    └── tools/weather.rs        # #[tool] async fn get_weather(...)
```

Several agents in one package: `agents/<name>/...` with the same slots and no nested `agent/`. Having both `agent/` and
`agents/` is a **build error** (eve silently prefers `agent/`). Names: [discovery](discovery.md).
