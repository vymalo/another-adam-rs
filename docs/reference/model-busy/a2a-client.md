# What an A2A client sees (`adam-a2a-runtime`)

A run with `state.model_wait.busy` shows `working`, the reason as status message, and the metadata `adam.wait: "model_busy"`
and `adam.retry_after_secs` (whole seconds; `WAIT_METADATA_KEY`, `WAIT_MODEL_BUSY`, `RETRY_AFTER_METADATA_KEY` of `adam-a2a`).
The metadata is gone once the model answers. A message or resume reaches the park as for any timer park
([`adam-a2a-runtime`](../../../crates/adam-a2a-runtime/README.md#a-run-parked-on-the-model)). Test:
`a_busy_model_is_working_with_the_wait_in_the_status_metadata` in `crates/adam-a2a-runtime/src/convert.rs`.
