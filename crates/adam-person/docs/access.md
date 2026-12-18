# adam-person: access and leases (ADR 0072, second slice)

- `PersonGate::read_with_ticket` is `read` plus the message's `Ticket` (assertion, thread, end time). Give it to
  `PersonAccess::hold` and nothing else. `Debug` prints none of it.
- `hold(ticket)` keeps the person's newest assertion in memory until it ends, for at most `MAX_HELD` (1024) persons.
- `check(sub, owner, name, Need::Read | Need::Write)` redeems a lease of the person's GitHub token once for the job
  (`LeaseSource`), renews it `RENEW_BEFORE` (30 s) before it ends, asks the host (`RepoAccess`), and returns `Ok(())` or
  an `AccessRefusal`.

| Item | What |
|---|---|
| `LeaseSource`, `Lease`, `LeaseError` | the lease: `POST {iss}/thread-tools/{thread}/person/lease` (`adam_service::HttpLeases`). `Lease` holds the token as a `SecretString`. `LeaseError`: `Refused`, `JobOver`, `NotLinked`, `NeedsRelink`, `Unavailable` (`Transient`) |
| `RepoAccess`, `RepoAccessError` | may this token read or write `owner/name`? GitHub's is `adam_code_host_github::GitHubRepoAccess`. `Ok(false)`: the person cannot see it. `Unreachable` and `TokenRejected` are errors, and the check refuses on both |
| `AccessRefusal` | closed, `Classify`: `NoPerson`, `NoAssertion`, `Lease`, `Host`, `NotAllowed(Need)` |

**Held in one process.** The assertion lives 5 minutes. A process that read no message (a split deployment's worker, or
one started after it) holds none and refuses every check. A job that outlives its assertion cannot lease again; the
next message starts a new lease (limits of the contract, `the-lease.md`).
