# adam-egress

An HTTPS-only forward proxy for the pods that run an agent's commands. It takes `CONNECT host:443` to allow-listed names and nothing else. It resolves the name itself, connects only to public IPv4 addresses and splices the bytes. No TLS interception, no credentials, no plain HTTP.

Library `adam_egress` and binary `adam-egress` (`tini -- adam-egress`, in the coder image). It needs no database. A `NetworkPolicy` that denies the run pod every other egress is what makes it the only way out.

```sh
EGRESS_ALLOW=registry.npmjs.org,.pythonhosted.org,github.com EGRESS_LISTEN=127.0.0.1:3128 \
  cargo run -p adam-egress
HTTPS_PROXY=http://127.0.0.1:3128 npm view left-pad version
```

- [What a request gets](docs/requests.md)
- [The allow-list and the address rules](docs/allow-list.md)
- [Variables](docs/variables.md)
- [Exit codes and logs](docs/exit-codes-and-logs.md)
- [What it does not do](docs/limits.md)
- [Tests](docs/tests.md)
