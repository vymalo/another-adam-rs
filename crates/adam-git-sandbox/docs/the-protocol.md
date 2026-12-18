# The protocol

One connection, one command. Frames in both directions:

```text
+------+--------------------+----------------+
| kind | length (u32, BE)   | payload        |
| 1 B  | 4 B                | length bytes   |
+------+--------------------+----------------+
```

| Kind | Direction | Payload |
|---|---|---|
| `0x01` request | client to server | JSON [`Request`](../src/protocol.rs); exactly one, and the first frame |
| `0x02` stdin | client to server | bytes for the command's standard input |
| `0x03` stdin end | client to server | empty: the standard input is closed |
| `0x81` stdout | server to client | bytes the command wrote to its standard output |
| `0x82` stderr | server to client | bytes the command wrote to its standard error |
| `0x83` exit | server to client | JSON `{"code": 0}` or `{"signal": 9}`; the last frame of a command that ran |
| `0x84` refused | server to client | JSON `{"reason": "bad_directory", "message": "..."}`; the last frame of a command that was not started |
