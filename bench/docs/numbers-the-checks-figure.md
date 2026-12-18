# The bench: the figure the ledger cannot answer

Part of [the three numbers](../NUMBERS.md).

The epic states the checks step as **61 % of the coder's tool time**. A ledger cannot support that, and not because of how it is recorded: nothing in it measures a tool's duration. A `call` record has `toolCalls` (how many the answer asked for), `toolNames` (which) and the token usage. Its `startedAt` and `endedAt` time the model call, not a tool. "Share of tool time" has no denominator.

`bench numbers` reports what the ledger has instead: **the `run_checks` share of the named tool calls**, beside a basis line that says so.

**The 61 % is published as *not measurable yet*.** It is not contradicted (it may come from a measurement nobody wrote down), but a ledger cannot reproduce it. The next rerun changes that only if it records tool durations. Two cheap ways to get a number:

* **Count calls, not time:** state the `run_checks` share of named tool calls, and drop the time claim.
* **Record tool time:** the coder's tools write their duration into the ledger (a new field of a tool's record). That is a change to the harness, not to this command.
