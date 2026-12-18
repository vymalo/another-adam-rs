# Fail closed

| What happened | Class | Written | Watermark |
|---|---|---|---|
| no URL or token, a URL that is not https (or loopback http), credentials in the URL | `Delegate::new` refuses (`ConfigError`, `Invalid`) | none | none |
| the card cannot be read, the connection fails, the delegate is down | `Transient` | none | unchanged |
| the card lacks `promotion/v1` | `Unsupported` | none | unchanged |
| the token is refused (HTTP 401 or 403 on the card, JSON-RPC `-32000`) | `Unauthenticated` | none | unchanged |
| the task fails or is cancelled | `Transient` | none | unchanged |
| the task is rejected, or asks for input or authorization | `Rejected` (the task is cancelled) | none | unchanged |
| no answer within `Delegate::timeout` (default 10 minutes) | `Transient` (the task is cancelled, best effort) | none | unchanged |
| the answer is not valid: wrong schema or pass id, an id that was not sent, a repeat, an unknown decision or field, a blank or over-long reason, a suggestion on a rejection, not one artifact of one `DataPart` | `Invalid` | none | unchanged |
| L2 is unreachable | the memory error's | none | unchanged |
