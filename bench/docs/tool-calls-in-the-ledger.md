# Tool calls in the ledger

Part of the [bench guide](../README.md).

**Calls per model turn.** The meter counts the tool calls each answer asks for and writes `toolCalls` on the settled record: a count, no text. A stream's count is its distinct tool call `index` and `id` pairs, so a gateway that gives every call index 0 is counted right. Every answer the meter relays is a turn, the agent's own title or summary requests too (0 calls). The report shows, per agent and arm: turns, calls asked, calls per turn, turns with several calls, most in one turn. That says whether the model asks for calls together, and what a limit on parallel tool calls (ADR 0049) can save.

**Calls by tool.** `toolNames` on the same record holds one name per call, in the answer's order. A name is cut to 64 characters with control characters dropped, and an answer keeps at most 64. The fold counts them per tool and run. The report prints one table per agent and arm. On the tasks both agents finish, the tool whose count differs most is the next slice. A call with no name (or past the 64 cap) is counted in the calls and shown in a `(no name)` row, never guessed from arguments.

A ledger from before either count says `n/a`. The names are the model's own text: shown in a report, never used for a decision of the harness.
