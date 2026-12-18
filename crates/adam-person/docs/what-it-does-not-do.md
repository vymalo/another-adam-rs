# What it does not do

| `RepoAccess`, `RepoAccessError` | The question to the code host: may the holder of this token read or write `owner/name`? The GitHub one is `adam_code_host_github::GitHubRepoAccess`. `Ok(false)` for a repository the person cannot see. `Unreachable` and `TokenRejected` are errors, and the check refuses on both |
| `AccessRefusal` | Closed, with `Classify`: `NoPerson`, `NoAssertion`, `Lease`, `Host`, `NotAllowed(Need)`. The text names no token, key or host |
| `Refusal` | Closed, with `Classify`: `Missing`, `Unauthenticated`, `NotThisMessage`, `OtherPerson` (class `Unauthenticated`) and `KeysUnavailable` (class `Transient`). The text says that the person is not verified and never which check failed |

## What it does not do
