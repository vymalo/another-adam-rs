# Parts, access tier, mode, reasoning level

## Data and files (ADR 0112)

```rust
let say = Say::new("").with_parts(vec![
    SayPart::Data { media_type: "application/json".into(), value: json!({"page": "Pricing"}) },
    SayPart::File { file_id: id, media_type: "application/pdf".into(), name: None, size: 1_048_576 },
]);
```

- `SayPart::Data` reaches the agent as one line `[data <type>: <JSON>]`, at most 4 KiB: data, never the
  person's words.
- `SayPart::File` names an uploaded file by id. The engine builds the same A2A message a server gets (a
  `file-ref+json` data part) and never reads the file.
- `Say::check` refuses no text and no parts, a data part with no media type, a file with no id or type.
  `Debug` shows a part's kind and size only.

## Access tier and effort (ADR 0036)

`Say::with_tier(AccessTier::Edits)` sets the tier of a message's run: `plan`, `edits`, `auto` or
`bypass`. It holds until a later message names another; the next run starts on `auto`.
`EngineBuilder::max_access_tier` is the cap (default `auto`); a higher request works under it.

The agent keeps to it in code: every agent, subagents too, refuses a call above the tier and says why.
`read_file`, `list_files`, `questions` need `plan`; `write_file`, `edit_file`, `apply_patch` need `edits`; an
MCP tool is `plan` only if its name starts `get_`, `list_`, `search_` or `read_`; anything unknown needs `auto`.
The tier limits tool calls, not what a command does.

## Mode (ADR 0039)

`Say::with_mode("plan")` sets the mode of a message's run, one of the `modes/<name>.md` of the agent's folder
(`agent-mode/v1`). The mode narrows the tools the model may call and adds its words. It never widens: the tier
still caps it. It holds until a later message names another.

The engine reads the folder's modes itself; the builder takes none. A name the folder does not declare, or any
name when it has no `modes/`, is `Invalid` with a sentence that begins `mode_not_offered`, and nothing is
written. A message to a child session cannot name a mode.

`Say::with_reasoning_effort` (ADR 0063): a level the model does not list is `Invalid`.
