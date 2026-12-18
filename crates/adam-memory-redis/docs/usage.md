# Usage

```rust
use adam_memory::{LessonSettings, MemoryScope, Scrubber};
use adam_memory_redis::RedisMemory;

let settings = LessonSettings::new(Scrubber::new(|text| text.to_owned()));
let memory = RedisMemory::open(
    "redis://127.0.0.1:6379",
    settings,
    MemoryScope::new("release-1"),
) // a URL that does not parse is refused here, not at the first lesson
.expect("the URL parses");
```

Every `RedisError` becomes a `MemoryError::Backend` (class `Transient`: an unreachable memory is a
transient tool error and the run goes on without it, ADR 0081 decision 12), except a `WRONGTYPE`
reply on a key the adapter owns, which is `MemoryError::Corrupt`: a value this adapter does not own
the shape of.

## Durability

Redis is a cache until its deployment says otherwise. A lesson store needs two settings the
adapter **documents and does not enforce** — it cannot reach the server's configuration:
