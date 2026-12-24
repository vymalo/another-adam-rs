# The points

| Point | Payload | Your verdicts | A `rewrite` carries |
|---|---|---|---|
| `message.received` | `text`, `files` (name, media type, size, reference; never bytes) | `continue`, `deny`, `rewrite` | `text` |
| `tool.before` | `tool`, `arguments` | `continue`, `deny`, `ask`, `stop`, `rewrite` | `arguments` |
| `tool.after` | `tool`, `text` | `continue`, `deny`, `stop`, `rewrite` | `text` |
| `model.request` | `kind` (`turn` or `compaction`), `temperature`, `top_p`, `max_output_tokens`, `metadata`, `headers`, `extra_body` | `continue`, `stop`, `rewrite` | the member to change |
| `compaction.before` | `context` | `continue`, `deny`, `stop`, `rewrite` | `context` |
| `run.ending` | `text`, `continuations` | `continue`, `deny` (keep going), `stop` | nothing |

- `deny` refuses the action and the run goes on with your reason. At `run.ending` it keeps the run going, and your reason is
  what the model reads next.
- `ask` parks the run for a person's approval (`tool.before` only). `adam-agent` refuses the call after 24 hours without
  an answer.
- `stop` fails the run with your reason.

An **observer** point is a catalogue event (`run.started`, `tool.completed`, `model.failed`, ...), an exact name, `ns.*` or
`*`. Its payload is the event: `kind`, `name`, `header` (`key`, `run`, `root_run`, `agent`, `at`), `fields` and `cut` (the
fields that were shortened). An observer that answers anything but `continue` is refused and counted as a failure.
