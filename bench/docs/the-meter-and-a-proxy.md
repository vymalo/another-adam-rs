# The meter behind a proxy

Part of the [bench guide](../README.md).

The meter uses `https.request`. It takes `HTTPS_PROXY` from the environment only when `NODE_USE_ENV_PROXY=1` is set **and** the Node release has it. *Verified 2026-11-17* in Node's changelogs (`CHANGELOG_V24.md`, `CHANGELOG_V22.md`, "http,https: add built-in proxy support in http/https.request and Agent", nodejs/node#58980): first in 24.5.0 (2025-07-31) and 22.21.0 (2025-10-20). `fetch()` has had it since 24.0.0, which the meter does not use.

* Each call opens its own connection, so an endpoint or proxy that closes an idle socket never fails the next call.
* With a proxy the default agent is kept, because Node applies the env proxy to it only, with `connection: close` on every request. The proxy is never bypassed (`upstreamAgent`, `bench/test/meter.test.mjs`).
* `bench doctor` warns when a proxy is set without the variable, or with an older Node, and says what to do.
* Everything else in the harness needs only Node 22.
