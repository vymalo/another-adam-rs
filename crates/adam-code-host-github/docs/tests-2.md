# Tests (2)

| Answer | Result |
|---|---|
| `200` with the permission, and the same `full_name` | `Ok(true)` |
| `200` without the permission, without `permissions`, or for another name | `Ok(false)` |
| `404`, `403`, `410`, a redirect, any other `4xx` | `Ok(false)`: a repository the person cannot see is the same answer as one that is not there |
| `401` | `Err(TokenRejected)` |
| a transport failure, a timeout, a `5xx`, a body that is not the answer | `Err(Unreachable)` |

The caller refuses on every case but the first. An owner or name that is not `A-Za-z0-9._-`, or is `.` or `..`, is never sent. The token appears in no error and no log. The API root is the deployment's (`GITHUB_API_URL`), so the token goes to one host. Tests: `src/person_access.rs`, on a mock.
