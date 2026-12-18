# adam-model-oauth: tests

Unit tests are in `src/lib.rs`. `tests/device_grant.rs` runs against a `wiremock` issuer, with no network. It covers a code and token after a pending poll, and renewal with a rotated token. It covers a refused renewal, a denied code, and a `401` renewed at once. A slow call is transient without the code. An endpoint on another origin and an issuer that is down are refused. `adam-model-responses` turns a `401` into a renewed call.
