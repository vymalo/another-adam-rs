# How a client sees an error

Over JSON-RPC the A2A server answers every error with HTTP 200 and an error object. A body that is not JSON gets `-32700`,
JSON that is not a request `-32600`, both with a null id.

Over HTTP+JSON the error is the A2A error's HTTP status (`-32001` 404; `-32002`, `-32004`, `-32602` 400. `-32603` 500) with
a `google.rpc.Status` body whose `ErrorInfo` names it (`TASK_NOT_FOUND`, ...). A body that is not JSON is `PARSE_ERROR`; a
query string that does not parse is `INVALID_PARAMS` ([bindings](../a2a-server/bindings.md)).
