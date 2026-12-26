# Export runs for training: one sample per turn

Part of [export runs for training](../export-runs-for-training.md).

A whole run is often longer than a small card trains on (12 GB fits about 8,000 to 16,000 tokens). With `--samples turn` each assistant turn is a record. It holds what the model was sent at that call (system prompt, tools, history) and its answer as the last message. Train on the last message only: each sample says `train_on: "last"`.

```sh
EXPORT_PSEUDONYM_KEY=... ADAM_PROFILE=coder adam-agent export --samples turn --max-tokens 16000 --require lang=rust --out turns.jsonl
```

| What | How it is exported |
|---|---|
| a run compacted mid-task | kept: its samples are the turns since its **last** compaction, each starting with the summary as the model saw it. Earlier turns are counted lost, never rebuilt |
| a turn whose tools changed | the tools recorded for that turn |
| a turn that was told the date (`current_date:`) | the date line, as it was sent, after the history |
| a sample over `--max-tokens` | left out whole and counted: cutting would part a tool call from its result |
| a sample the store cannot rebuild exactly | `sample.exact: false` (a result shortened later, tools not recorded, a turn not placed for sure). Keep `exact: true` for a strict dataset |

Each sample carries `sample: {turn, index, of, exact}` and the run's fields. The budget is an estimate: count with your
tokenizer before training.
