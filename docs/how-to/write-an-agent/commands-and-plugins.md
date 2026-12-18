# Write an agent: commands and plugins

Part of [what goes in the folder](what-goes-in-the-folder.md).

## Commands

`commands/review.md` has a `description`, an optional `argument-hint` and a body with `$ARGUMENTS` or `$1` to `$9`.
The card lists it; a person types `/review acme/app`; the agent expands it before the run. A `/word` that is not yours
stays text, and nothing in a template is executed ([format](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#commands-commandsnamemd)).

## Plugins

`plugins:` names hooks the deployment compiled in, never a program. An entry is a name or `{name, options}` of
scalars, registered by the binary or host (`AgentDef::plugin`, `plugin_with`). An unregistered name stops startup
(exit 78); an option that looks like a secret is refused. A subagent runs its parent's plugins, then its own.

Both profiles register one, `audit` (*verified 2026-12-14*, `crates/adam-coder/src/audit.rs`): `plugins: [audit]`. It
only observes: one JSON line per event to the log (target `adam_audit`), and an OTLP log record when an endpoint is
set. It records a refused hook program as `tool.denied` with the reason. Any hook of your own needs a host that
registers it ([the key](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#file-formats)).
