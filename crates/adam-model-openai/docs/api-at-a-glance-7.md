# API at a glance (7)

* A transport failure is a `Transient` that keeps the `reqwest` error as its `source`, except a connection that could
  not be made (refused, no route, a name that does not resolve), which is `Unreachable`, of class `Transient` too. A
  timeout, the connect timeout included, stays `Transient`, and so does a TLS handshake that failed (a `rustls::Error`
  anywhere in the chain, `io::Error`s opened with `get_ref`): `transient model error: TLS handshake failed`, since
  waiting cures neither a CA not trusted nor a name that does not match.
  **Visible change:** a refused connection's message was `transient model error: connection failed` and is now
  `the model endpoint could not be reached`; a body that is not JSON is a `Protocol`
  that keeps the parser's error. The message does not repeat the source.
* A response that stops short is `Transient`, so the runtime retries the turn: a stream (or `[DONE]`)
  that ended with no `finish_reason`, a last chunk cut off mid-JSON, a body cut off mid-JSON. A *complete*
  chunk that is not JSON, and a complete non-streamed body whose choice has no `finish_reason` (absent or
  `null`), stay `Protocol`: a server that never sends it fails fast, not after every retry.
