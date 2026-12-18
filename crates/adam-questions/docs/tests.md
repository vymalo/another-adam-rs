# Tests

```sh
cargo nextest run -p adam-questions --locked
cargo check -p adam-questions --locked --target wasm32-unknown-unknown   # also aarch64-apple-ios, aarch64-linux-android
```

`tests/vectors/` holds the shared vectors, as JSON any other implementation (the Dart client, the orchestrator) can
read:

| File | Cases |
|---|---|
| `valid-sets.json` | `{name, set}`: sets that pass, including every limit at its maximum |
| `invalid-sets.json` | `{name, set, code, question?}`: each `SetCode` at least once, and `unparsable` for a set the parser must refuse |
| `valid-answers.json` | `{name, set, answers, threadFiles?, fileTypes?}`: `set` names a set of `valid-sets.json` |
| `invalid-answers.json` | the same with `code` and `question?`: each `AnswerCode` at least once |

`tests/vectors.rs` runs them, checks that every code has a vector, that a set survives a round trip, and that the
response schema accepts every valid answer.
