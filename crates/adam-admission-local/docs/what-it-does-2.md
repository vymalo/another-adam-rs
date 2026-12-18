# What it does (2)

* One pool per `Pool::ALL`, each a semaphore of `Budget::limit(pool)`. `Pool::CommandMemory`'s
  permits are MiB, so its semaphore is weighted and a command reserves what it is expected to use.
* One semaphore per conversation in each pool, of `per_conversation_share` of the pool (at least
  one), so no conversation holds more than its share while another waits. An ask larger than the
  share is admitted without a seat — a command's memory reservation cannot be split — and the
  pool's own permit still bounds the process.
* When the budget names `tokens_per_minute`, one bucket refills continuously and a
  `Pool::ModelCalls` ask with `tokens` charges its estimate. Tokens are a rate, not a reservation:
  a permit that ends (a cancelled call) does not give them back. A single ask over the whole rate is
  `Refused::TooLarge`.
* An ask whose wait runs out is `Refused::Busy { pool, retry_after: Some(RETRY_AFTER) }`: a run
  parks until `retry_after` and asks again. It never fails a run because a slot was busy.
* `snapshot()` reads the semaphores' free permits: what it says is held is exactly what the live
  permits hold, and a waiting ask is counted while it waits.
