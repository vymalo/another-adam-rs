# Agent skills

For agents: [skills.md](../../.agents/docs/how-to/install-the-adam-skills.md), on how skills are installed, pinned and
written.

This repository provides six skills to the repositories that integrate adam-rs. A skill is a set of instructions a
coding agent loads when the task matches. Install with the [skills CLI](https://github.com/vercel-labs/skills):

```sh
npx skills add vymalo/another-adam-rs --list                     # what is on offer
npx skills add vymalo/another-adam-rs --skill adam-agent-folder   # one skill
npx skills update -p -y                                           # later, to move to the latest
```

| Skill | Use it to |
|---|---|
| `adam-agent-folder` | write or change an agent that is only a folder, and serve it with `adam-agent` |
| `adam-embed` | host adam agents in your Rust program, or in an application with no server |
| `adam-store-adapter` | implement a `Store` or `Notifier` for another backend and pass its testkit |
| `adam-a2a-extensions` | know which A2A extensions an agent supports, how a client activates them, how to add one |
| `adam-coder-deploy` | build, publish and deploy the coder image and its Helm chart |
| `adam-upgrade` | move a repository that consumes adam-rs from one revision to another |

Your `skills-lock.json` pins the revision you installed; each skill reads adam-rs files at that revision.
