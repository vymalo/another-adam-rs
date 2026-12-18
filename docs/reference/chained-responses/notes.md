# Signed prompts, what is not chained, savings

**Signed prompts.** The person's envelope (`Prompt-User-Signature`, `Prompt-Binding`) goes in headers, never the body. The
gateway checks that the binding hashes to the envelope, who the person is and the envelope's age, not the body (*verified*
2026-12-05, adam-gateway's `signed_agents.rs`). The workload's signature seals whatever body is sent; a chained body is signed
and bound as a full one.

**Not chained.** Background and batch calls are `store: false` with the whole history. `ResponsesClient::with_chaining(false)`
does the same for every call; a provider under zero data retention needs it.

**Savings.** Take a 10-turn chat: one tool call per turn (two model calls), 6 KB system prompt, 12 tools, 2 KB tool output, 800 B answer. Request bodies total 571 KB unchained and 266 KB chained (53% less). With a 1.5 KB encrypted reasoning item per turn: 869 KB
against 266 KB (69% less). The last request drops from 45 KB (75 KB with reasoning) to 14 KB. The system prompt and tools are
sent every time and set the floor. *Measured* 2026-12-05 against a mock, with these sizes assumed.
