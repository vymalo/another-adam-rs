# The assertion is held in memory, in one process

* It does not log the assertion, write it to disk or put it in a context. `PersonGate::read` lets only `VerifiedPerson` leave; `read_with_ticket` also lets the `Ticket` leave, for `PersonAccess::hold`, which keeps it in memory until it ends.
* It does not remember a `jti`. One assertion is for one message id, and a message that is sent again carries the same id.
* It does not write a token or an assertion to disk, a log, a context or a span, and `Debug` prints neither.
* It does not fall back. A person who is not held, a lease that is refused, a GitHub that cannot be asked and a token GitHub rejects are all refusals. The credential of the GitHub App is never used in place of the person's.

## The assertion is held in memory, in one process

The lease needs the assertion of the job's message, and the assertion lives 5 minutes. `PersonAccess` keeps it in the memory of the process that read the message. A process that reads no message (the worker of a split deployment, or a process that started after the message) holds none and refuses every check. A job that outlives its assertion cannot lease again, and the next message of the person starts a new lease. Both are limits of the contract (`the-lease.md`, "Limits"), not choices of this crate.
