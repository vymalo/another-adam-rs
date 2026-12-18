# The rules (2)

- **Fail closed.** A missed deadline, a line that is not JSON, an unreadable reply or a dead child
  is an error, never a `Continue`: the call is refused, the message is not sent.
- **Killed and restarted.** A program that closes its output or writes what it must not is killed
  at once; three deadlines in a row kill it too. Its deciding points are `Transient` until its
  backoff elapsed (1 s, doubling to 30 s), and then it is started again. One kill advances the
  backoff once, however many calls saw it.
- **No I/O under the lock.** A writer thread owns the program's stdin and takes lines from a bounded
  queue, a reader thread owns its stdout: a program that stops reading is treated as broken, never
  waited for. The queue and the reply a call waits for are an `adam_cell::Cell` and a parked thread
  (`std::thread::park_timeout`), not a channel of `std` (ADR 0101).
- **Only what it should see.** Each payload is scrubbed whole, and a rewrite is applied only when
  the scrubbed payload equals the real one (`Invalid`, so denied): a program cannot write a
  redaction marker into a real call. A verdict's reason is scrubbed too. The child gets an empty
  environment, then `SAFE_VARS`, then the configuration's variables; stderr is logged scrubbed.
