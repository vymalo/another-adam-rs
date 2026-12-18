# Messages to a parked run

Continues [model-park](model-park.md).

**Messages.** `ListTasks` returns parked tasks by those states. A message with the parked task's `taskId` is delivered, timer or not. Metadata `adam.resume: true` (`RESUME_METADATA_KEY`) makes a **resume**, read before the inbound function, so it may have no text: it delivers a wake-up of kind `adam.resume` that the loop drops. For a run waiting on a parked child, the loop sends the child one resume; the words of a message stay at the root. A task not parked on the model refuses with `InvalidParams` `NOT_PARKED` and writes nothing; a resume names its `taskId`. A child session's round is resumed the same way.

Contract: [A2A server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model). Tests: `tests/model_park.rs`, and units in `src/convert.rs` and `src/model_park.rs`.
