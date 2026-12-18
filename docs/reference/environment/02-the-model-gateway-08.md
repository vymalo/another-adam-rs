# The model gateway (8)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_PARK_LIMIT` | how long a run may wait on the model on a timer, from the first park in a row, before it fails with the last reason (ADR 0067): a model call the gateway refused under a provider that parks (`MODEL_AUTH=injector` or `leaf`) does not fail the run, which waits 30 s, then twice as long at each park in a row up to 15 min, and makes the same call again; behind the injector or the leaf a gateway that cannot be reached parks too, once the retries are spent. A park until woken (a usage limit reached) is not counted: it never fails on its own, and pauses the run's deadline. Whole seconds, or a number with `s`, `m`, `h` or `d` (`24h`), from 60 s to 30 d; anything else is exit 78. See [the A2A server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model) | `24h` |
| `MODEL_OAUTH_ISSUER` | with `device`: the issuer; its `/.well-known/openid-configuration` names the device and token endpoints, which must be on its origin. `https`, or `http` on a loopback address (else exit 78) | required with `device` |
| `MODEL_OAUTH_CLIENT_ID`, `MODEL_OAUTH_SCOPE` | with `device`: the public client the issuer knows the process as, and the scope asked for | client required with `device`; scope `offline_access` |
| `MODEL` | the agent's model alias | required by `all`, `worker` |
