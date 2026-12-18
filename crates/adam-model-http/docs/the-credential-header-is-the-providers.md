# The credential header is the provider's

The endpoint sends whatever headers `ModelCredentials::headers` gives, as sensitive values. Chat
completions use `StaticBearer` (`Authorization: Bearer`); a wire that reads another header gives
`adam_model::StaticKeyHeader::new("x-api-key", key).with_header("anthropic-version", "2023-06-01")`.
A provider may not set the headers that frame the request (`content-type`, `content-length`,
`accept`, `host`, `transfer-encoding`), and `extra_headers` may not name `authorization` or
`proxy-authorization`. The person's signature is a provider too (`adam_model::InjectedRun`): it sends the pair of the call's `prompt_statement`
byte for byte, so a new path or body needs no change here. adam signs no call (the owner's decision of 2026-12-03).

No retries, no backoff: failures are returned classed, and the runtime decides.
