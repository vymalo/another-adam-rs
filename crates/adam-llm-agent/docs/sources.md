# adam-llm-agent: sources

When a run ends with an answer, the agent names the pages the answer rests on. The output gets a `sources` member
(`adam_runtime::OUTPUT_SOURCES`), a list of `Source` (`url`, `title?`, `snippet?`). An answer with no source has no member.

A link is a source when both are true:

1. The answer cites it, bare or as `[words](https://…)`.
2. A tool gave it to the run: the link is in a result that is not an error, or in the `url` or `uri` argument of a call that worked.

So a link the model remembers, or invents, is never shown as a source. Only `https` links count, and `MAX_SOURCES` (20) is
the most one answer names.

The title and the snippet come from the tool's result: the members of a JSON object that holds the link, a `Title:` line, or the
words of a markdown link. Without one, the title is what the answer calls the link.

A summary of the history does not lose them: the links of the turns it drops stay in the conversation, at most 200 of them.

The title and the snippet are a tool's words, so they pass through `StepIo` like every [step](steps.md): redacted first. With
`StepIo::off()` only the link is sent. [`adam-a2a-runtime`](../../adam-a2a-runtime/docs/sources.md) says how a client reads them.
