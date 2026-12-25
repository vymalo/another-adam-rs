# adam-ui: drawing a `show` call while it is written

A screen that asked for `text-stream/v1` sees a `show` call grow. Each block appears once it fits its schema. A
table, a set of cards or a plan grows entry by entry.

- **Who reads.** `Tool::preview` gives a reader of the call's argument text (`ReadArguments`). The loop hands it the
  text so far at most every 200 ms. Only `show` has one. It needs a catalog this process already holds.
- **What is drawn.** Only what is certain. An unfinished string or number waits, and so does an unfinished list of plain
  values: half a series is another series. A block that cannot be drawn yet waits; one on the screen stays.
- **On the wire.** `RunEvent::SurfaceDelta`, served as `text-stream/v1` chunks with `"kind": "a2ui"`. The whole text is
  lines, each one A2UI message as JSON. A reader that does not know the kind ignores the chunk.
- **How it ends.** With `lastChunk`, then the call's artifact, which has the same surface id and takes its place. A call
  `show` refuses ends with `abandoned: true`, and the screen takes the drawing away.
- **Limits.** 48 KiB per drawing and 128 KiB of arguments. Past them the artifact brings the rest.

Nothing of it is durable, and nothing runs on it. A hook that refuses the call refuses it after the person saw the
drawing begin; the drawing then goes away with the turn.

A wrapper of a tool forwards `preview`, and scrubs it with `Preview::scrubbed` when it scrubs results.
