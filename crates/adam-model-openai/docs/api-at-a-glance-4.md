# API at a glance (4)

* A tool call the server gave **no id** (or an empty one) gets one made up: `call_` and 16 random hexadecimal digits, new for every
  call of every response and the same in the stream and in the assembled message. It used to be `call_0`, `call_1`... in every
  turn, and an id is what ties a person's answer to the call that asked. The agent journals the response with its ids, so a
  resumed run reads the ones that were made (`adam-llm-agent`'s `call_ids_a_client_made_up_are_journaled_and_a_resumed_run_keeps_them`).
* `Retry-After` (seconds or HTTP date) surfaces in `ModelError::RateLimited`.
* `timeout` bounds a whole `complete` call; for `stream` it bounds the wait
  for headers and then the silence between chunks.
* Response size caps, all constants: a body over 16 MiB, an SSE line over 1 MiB,
  one event's `data:` over 4 MiB, or a stream over 64 MiB is refused with a
  `Protocol` error (class `Corrupt`) before the buffer grows past the cap. A
  gateway that streams one endless line can no longer grow the process without bound.
* The key is a `SecretString`, sent as a sensitive `Authorization: Bearer`
  header, and never appears in `Debug`, errors or logs. An empty key sends no
