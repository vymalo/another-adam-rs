# Where it sits (3)

* `SinkFixture { sink: Box<dyn RecordSink>, readback: Box<dyn Readback> }`; `Readback` (async
  `records()`): the records the destination holds now, as its reader would see them.
* `SharedBuffer`: a `Write` several handles share, and the `Readback` of JSON Lines in it.
* `cases::source::*`, `cases::sink::*`: the cases as plain async functions.
* `skipped`: re-export of `adam_core::testing::skipped`.
