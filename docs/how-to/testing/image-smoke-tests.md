# Testing: image smoke tests

Part of [other checks](other-checks.md).

`cargo xtask image container-smoke <image>` and `cargo xtask image agent-smoke <image>`. With
`EXPECT_REVISION=<commit>` (the image's `ADAM_BUILD_REVISION`) they also check the card's version and `build/v1`.
Each starts the image twice and runs `cargo xtask image http-smoke`:

* Defaults (`EXPECT_STANDARD=false`): the card lists no interface, and the standard bindings, `/docs` and
  `/openapi.json` are not served.
* `A2A_BINDINGS=standard` and `A2A_DOCS=true` (`EXPECT_STANDARD=true`): the card has two interfaces, `/docs` and
  `/openapi.json` are public, both bindings need the token, and a task completes.

`cargo xtask image agent-image-smoke` does the same for the agent image.
