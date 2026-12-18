# adam-git-sandbox: the protocol

One connection, one command. A frame is a kind byte, a big-endian `u32` length, then the payload.

| Kind | From | Payload |
|---|---|---|
| `0x01` request | client | JSON `Request`; exactly one, first |
| `0x02` / `0x03` | client | stdin bytes / stdin end |
| `0x81` / `0x82` | server | stdout / stderr bytes |
| `0x83` exit | server | `{"code": 0}` or `{"signal": 9}`; last frame of a command that ran |
| `0x84` refused | server | `{"reason", "message"}`; last frame of a command that did not start |

A payload is at most 4 MiB, in frames of at most 32 KiB. The server reads a request within 10 s and at most 256 MiB of input. An unknown kind, a bad payload or a second request ends the connection.

```json
{"v": 1, "argv": ["-c", "core.hooksPath=/dev/null", "status", "-z"],
 "cwd": "/work/workspaces/run-1/lib",
 "env": [{"name": "GIT_DIR", "value": "/work/git/lib.git"}]}
```

`argv` follows `git`. The server puts its own `git` first, **whatever the request says**. Unknown fields and any `v` but `1` are refused.

`reason`: `bad_request`, `unsupported_version`, `no_arguments`, `bad_directory`, `spawn_failed`, `shutting_down`. The message names no argument and no variable value.

## Strings that are not Unicode

On Unix a non-UTF-8 string crosses as `{"b64": "..."}`. Windows strings are UTF-16, so only valid Unicode crosses:

- A Windows client with an unpaired surrogate fails with `ProtocolError::NotUnicode` (`Invalid`).
- A Windows server refuses a non-UTF-8 `b64` as `bad_request`, never changing it.
