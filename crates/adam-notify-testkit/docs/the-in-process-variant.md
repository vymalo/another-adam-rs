# The in-process variant

The calling crate needs `tokio` (features `macros`, `rt-multi-thread`) as a
dev-dependency. Give each pair its own channel or topic so parallel cases do not
hear each other; the cases themselves use fresh run ids. A case may see a
`Delivery::Resync` at any time and skips it.

## The in-process variant

`tests/local.rs` runs the suite against `LocalNotifier` with `cases::local_pair()`:
both sides share one notifier and one `BroadcastSink`, because inside one
process there is no transport. So `events_cross_once_without_echo` is only a
harness check there (each subscriber sees the event once); it is meaningful for
adapters that carry events, where an echo would show as a duplicate. The other
six cases are meaningful as they are.

## The lossy notifier
