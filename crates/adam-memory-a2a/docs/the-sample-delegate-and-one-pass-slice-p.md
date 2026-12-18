# The sample delegate and one pass (slice P4)

Two examples, whose sources are in `dev/promotion-delegate/`, make the extension runnable:

* `promotion-delegate` is a small A2A server (`adam-a2a`) whose card declares `promotion/v1`
  (`ExtensionConfig::promotion()`) and which judges by a fixed rule, with no model: approve, unless the remedy holds
  `rm -rf`, `--force`, `--no-verify` or `| sh`, then reject. An approval suggests the remedy as a sentence and a rationale
  that counts the evidence, and echoes the root cause and audience. `DELEGATE_LISTEN` (default `127.0.0.1:8095`) and
  `DELEGATE_TOKEN` (default the dummy `dev-token`) configure it.
* `promotion-pass` runs one `A2aPass` over in-process stores (`adam-memory-testkit`) with two candidates against the
  delegate at `DELEGATE_URL`, and prints one `key=value` line per fact.
