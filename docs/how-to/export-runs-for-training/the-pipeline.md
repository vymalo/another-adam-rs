# Export runs for training: the pipeline

Part of [export runs for training](../export-runs-for-training.md).

![From tasks to a tuned model and back](pipeline.svg)

1. **Collect.** Run `adam-coder` ([locally](../run-locally.md) or [in a cluster](../deploy-the-coder.md)) on a strong teacher model. Give it a store that keeps its runs, and tasks in the target stack. Use real tasks and ones another model writes, sent over [A2A](../../reference/a2a-server.md) in batches.
2. **Export** the finished runs: `--status done --require lang=rust --require dep=cratestack`, and `--verified-only`.
   Facets are guessed: read a sample before you trust a filter.
3. **Curate.** Drop duplicates and runs longer than the trainer's context, or export per turn with a budget.  **Never let a model rewrite a trajectory:** a rewritten tool result teaches a world that
   does not exist.
4. **Mix and fine-tune.** adam's runs teach the harness, not the language. Mix in a general corpus and instruct data, then SFT a small instruct model with its own chat template. Records use the OpenAI chat shape (`messages` with `tool_calls`, and `tools`). Qwen's templates and common SFT tools accept it (*unverified*, from memory).
5. **Evaluate.** Serve the tuned model OpenAI-compatibly and run [the benchmark harness](../../../bench/README.md)
   with its `endpoint` set to the model. Outside the harness, point the coder's `MODEL_BASE_URL` and `MODEL` at it.
6. **Iterate.** The tuned model's verified runs become more data; a failed and a successful run on one task can make a
   preference pair.

The harness resets its database each run: collect with a coder of your own.
