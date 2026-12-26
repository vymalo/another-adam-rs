# Optional a2a features, signing, traces and notifications (4)

| Variable | Meaning | Default |
|---|---|---|
| `PERSON_MODE` | whether the agent reads the person's signed assertion: `off`, `optional` or `required`. `off`: the card lists nothing and nothing is verified. `optional`: the card lists `identity/v1`; a message with a valid assertion names the person, one with none is served and the agent acts as no person. `required`: a message with no valid assertion is refused. A bad assertion is refused in both, for a `schedules/v1` call too. Any other word is exit 78. When it is not `off`, the self-improvement memory is kept apart for each verified person ([whose memory](05-the-agent-folder-and-export-08.md)) | `off` |
| `PERSON_REQUIRED` | the card entry says `required: true`, so the orchestrator sends no message it cannot give an assertion to. `PERSON_MODE=required` implies it. `true` or `false`; with the mode `off`, `true` is exit 78 | `false` |
| `PERSON_ISSUER` | the assertions' `iss`, exactly as the orchestrator writes it: an http(s) URL with no query, fragment or trailing slash. Needed when the mode is not `off` | unset |
| `PERSON_AUDIENCE` | the assertions' `aud`: this agent's card URL, exactly as the orchestrator calls it. An assertion made for another card is refused. Needed when the mode is not `off` | unset |
| `PERSON_JWKS_URL` | where the orchestrator's keys are, its `/identity/v1/jwks.json`. They are fetched with a 5-second limit, no redirect and at most 16 KiB, kept 5 minutes and fetched again at most once every 10 seconds. Needed when the mode is not `off` | unset |
| `PERSON_CA_FILE` | a PEM file of certificates trusted for `PERSON_JWKS_URL` and for the GitHub leases at `PERSON_ISSUER`, beside the default roots. Needed when the orchestrator has a private CA: `MCP_CA_FILE` does not cover it. A file that cannot be read or holds no certificate is exit 78 | unset |
