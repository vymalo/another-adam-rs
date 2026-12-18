# Where it sits (4)

| `HttpEndpoint::request(Method, suffix, Post)` | `post` for another call on the same endpoint: `Method::Get` or `Post` on the URL plus `suffix` (`/resp_1`, `/resp_1/cancel`, `/resp_1?stream=true&starting_after=7`), with the same credentials, signing, `401` retry and status mapping; a `Get` sends no body. The caller checks any id it puts in `suffix` |
| `HttpEndpoint::{url, endpoint, timeout, with_credentials, with_extra_roots}` | the URL as sent (and signed), the stable endpoint id, the provider that replaces the first one, the CA roots trusted beside the defaults |
| `endpoint_id(prefix, base)`, `endpoint_for_logs(url)` | the id of an endpoint is `{prefix}:` and 16 hex digits of the SHA-256 of the base URL. **Each wire passes a prefix of its own** (`openai` for chat completions, which journals already hold), so two wires on one URL never share a `ProviderTurn` binding; `endpoint_for_logs` is the scheme, host and port only |
