# The wire: standard bindings for every caller, the compact signed binding for first-party callers

For operators, embedders and client authors. Status: **planned**. ADR 0113 accepted the design on 2026-12-07; nothing under
"Target" is built. "Today" describes the code at `82a638fe`. Inventory, phases, guardrails:
[the agent page](../../.agents/docs/reference/wire.md).

![Two kinds of caller reach one handler](wire/callers.svg)

- [Two kinds of caller and the rules](wire/rules.md), [words](wire/words.md)
- [The agent's endpoints](wire/endpoints.md)
- [What an adam agent sends](wire/outbound.md)
- [A call on the signed binding](wire/signed-call.md)
- [Large bodies](wire/large-bodies.md)
- [What A2A allows](wire/a2a-allows.md)
