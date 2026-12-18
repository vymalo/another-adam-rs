# `GitHubRepoAccess`: what a person may do on a repository

An `adam_person::RepoAccess` (ADR 0072, second slice). `may(token, owner, name, need)` sends
`GET /repos/{owner}/{name}` with **the person's own token** and reads `permissions.pull` (`Need::Read`) or
`permissions.push` (`Need::Write`). It follows no redirect, takes 20 seconds at most and reads 256 KiB at most.

| Answer | Result |
|---|---|
| `200` with the permission and the same `full_name` | `Ok(true)` |
| `200` without it, without `permissions`, or for another name | `Ok(false)` |
| `404`, `403`, `410`, a redirect, any other `4xx` | `Ok(false)`: an invisible repository looks like a missing one |
| `401` | `Err(TokenRejected)` |
| transport failure, timeout, `5xx`, unreadable body | `Err(Unreachable)` |

The caller refuses on every case but the first. An owner or name outside `A-Za-z0-9._-`, or `.` or `..`, is
never sent. The token is in no error and no log. The API root is the deployment's `GITHUB_API_URL`, so the token
goes to one host. Tests: `src/person_access.rs`, on a mock.
