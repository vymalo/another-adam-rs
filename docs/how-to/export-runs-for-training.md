# Export runs for training

`adam-agent export` (with `ADAM_PROFILE=coder` for the coder's runs) writes the runs in the store as training records. A record is one JSON line per run, or per assistant turn, in the chat shape most fine-tuning tools read. Use them to train a small model on what a strong model did with adam as its harness (ADR 0087). For agents: [invariants, gates and evidence](../../.agents/docs/how-to/export-runs-for-training.md).

* [The command and its flags](export-runs-for-training/export.md)
* [Verified pull requests](export-runs-for-training/verified-pull-requests.md)
* [One sample per turn, for a small GPU](export-runs-for-training/one-sample-per-turn.md)
* [What leaves the store](export-runs-for-training/what-leaves-the-store.md)
* [The pipeline](export-runs-for-training/the-pipeline.md)
