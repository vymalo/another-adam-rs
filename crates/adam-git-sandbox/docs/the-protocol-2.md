# The protocol (2)

A payload is at most 4 MiB; data is cut into frames of at most 32 KiB. A client stays connected until it has read the last frame; a
connection that ends earlier is how it says it has gone. The server reads a request within 10 s, and at most 256 MiB of standard
input from one client. A frame of an unknown kind, a payload that is not what its kind says and a second request end the
connection. The request:

```json
{
  "v": 1,
  "argv": ["-c", "core.hooksPath=/dev/null", "status", "--porcelain=v1", "-z"],
  "cwd": "/work/workspaces/run-1/lib",
  "env": [{"name": "GIT_DIR", "value": "/work/git/github.com/acme/lib.git/worktrees/run-1+lib"}]
}
```

`argv` is what follows `git`. The server puts its own `git` in front of it, **whatever the request says**.
An argument that looks like a program, a shell or another git is an argument. A string that is not UTF-8 crosses as `{"b64": "..."}`; see "Strings that are not Unicode" below. Unknown fields are refused,
and so is any `v` but `1`. `reason` is one of `bad_request`, `unsupported_version`, `no_arguments`, `bad_directory`, `spawn_failed`,
`shutting_down`; the message names no argument and no value of the environment.

### Strings that are not Unicode
