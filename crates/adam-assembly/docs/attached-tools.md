# The conversation's attached tools

`BoundDef::attached_tools(source)` gives every agent the tools of the servers attached to the conversation
(`adam_ui::Ui::source()`). What the agent sees follows `tools_loading`:

| `tools_loading` | First request | The rest |
|---|---|---|
| `eager` | every tool the source lists | nothing to load |
| `lazy` (default), `searchable` | the tools the source marks eager, plus `load__group__mine` if more exist | behind that loader |

The loader takes `{query?, offset?, limit?, list_only?}`, ranks tools by words of `query`, pages them
(10 by default, 25 at most) and lists or loads the page. A small model can ask it about the person's topic,
as if it searched the web. A search that matches nothing therefore says that nothing was looked up, names the
attached tools the agent already has, and asks it to tell the person when no tool fits. A load stores tool **names**, never the query, and
its schema is constant, so the tools array does not move with what a thread attached. A call to a tool the
run did not load is refused. A loaded tool stays loaded on a turn its source cannot list it (an expired
grant). An agent that already has a tool named `load__group__mine` is refused at `model`
(`Error::ReservedLoaderName`). Tests: `tests/attached.rs`.
