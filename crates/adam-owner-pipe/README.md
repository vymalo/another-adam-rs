# adam-owner-pipe

Named pipes for Windows that **only the user who made them can open**.

A Windows named pipe with no security descriptor lets `Everyone` read it, so another user can take a connection from
the real client and read what a command writes. This crate makes the pipe with its own descriptor, and keeps the one
`unsafe` out of [`adam-git-sandbox`](../adam-git-sandbox/README.md), which stays `forbid(unsafe_code)`.

- **Who may open it:** a protected DACL with one entry, all access for the SID of the process token's user. None for
  the system, administrators or `Everyone`.
- **A name taken first:** the first instance uses `FILE_FLAG_FIRST_PIPE_INSTANCE`. If another process has the name, the
  call fails and the server does not start.
- Remote clients are refused. Child handles are not inherited.
- **A server that is not ours:** `open_client` compares the server process's user with `ExpectedOwner`, and refuses
  before it sends anything ([more](docs/client.md)).
- **A private directory:** `make_directory_private`, used by `adam-workspace`. The crate logs and writes nothing.

```rust,ignore
let rule = adam_owner_pipe::OwnerOnly::current_user()?;
let first = rule.create(name, true)?; // fails when the name is taken
let next = rule.create(name, false)?; // for the next client
let client = adam_owner_pipe::open_client(name, &ExpectedOwner::CurrentUser)?; // refuses a squatter
```

`OwnerOnly` exists on Windows only. `validate_name` (`\\.\pipe\` and one segment), `owner_only_sddl` and their errors
build everywhere. What each check covers: [checks](docs/checks.md).
