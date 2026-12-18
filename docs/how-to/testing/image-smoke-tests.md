# Testing: image smoke tests

Part of [other checks](other-checks.md).

`sh docker/coder/test/container-smoke.sh <image>` and `sh docker/coder/test/agent-smoke.sh <image>`. With
`EXPECT_REVISION=<commit>` (the image's `ADAM_BUILD_REVISION`) they also check the card's version and `build/v1`.
Each starts the image twice and runs `docker/coder/test/http-smoke.sh`:

* Defaults (`EXPECT_STANDARD=false`): the card lists no interface, and the standard bindings, `/docs` and
  `/openapi.json` are not served.
* `A2A_BINDINGS=standard` and `A2A_DOCS=true` (`EXPECT_STANDARD=true`): the card has two interfaces, `/docs` and
  `/openapi.json` are public, both bindings need the token, and a task completes.

`docker/agent/test/smoke.sh` does the same for the agent image.
