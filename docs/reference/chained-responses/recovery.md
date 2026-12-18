# Recovery

**The provider forgot the response.** HTTP `404` with `response_not_found` (adam-gateway, *verified* 2026-12-05 in its
source) or `previous_response_not_found` (OpenAI, *unverified*: from memory) means the id expired or was deleted. The client
sends the whole history once, as a new chain. A second refusal is the call's error, class `NotFound`. The adam-gateway keeps a
response for `responses.retention` (60 days in production). It answers the same code when an older response of the chain is
missing, because it rebuilds a chain from every stored response in it.

**A provider that stores nothing** can answer `"store": false` whatever the request asked. The client keeps no id for that
turn, and the next request sends the whole history. No `store` member, or `true`, chains as before. A refused
`previous_response_id` is not retried in full unless the endpoint says the response is unknown (the codes above). Another
`400`, such as `previous_response_id` listed as unsupported, stays `InvalidRequest`: no verified error shape exists, and
matching message text would be a guess. DeepInfra's docs say it stores nothing and lacks `previous_response_id` (*verified*
2026-12-06, <https://docs.deepinfra.com/apis/responses.md>, no live call).

A provider that ignores the id: [see here](ignored-id.md).
