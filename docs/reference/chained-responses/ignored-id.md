# A provider that ignores the id

A gateway can answer `200` and ignore `previous_response_id`: the model sees only the new
input. It does not echo the id; OpenAI's API is expected to (response object and `response.created` carry it; *unverified*).
So the client checks every chained call. `complete`: the response must carry the id sent. `stream`: the first event must be a
`response.created` carrying it (the client reads to it. Then decodes the whole stream, those bytes included, so no delta is
lost). On a missing or different echo the client drops that answer, logs one warning. And resends with the whole history,
`store: false` and no id, as does every later call of that client and its clones. A provider that echoes keeps its chain.
