# See also

* Unit tests in `src/lib.rs`: the form encoding, `slow_down`, the issuer's scheme, the token type, `Debug`.
* `tests/device_grant.rs`: against a `wiremock` issuer: the code shown and the token after a pending poll, the first
  call starting the sign-in, renewal before expiry with the rotated refresh token spent next, a refused renewal
  signing out with no new code, a denied code, a `401` renewed at once, a call that waits too long being transient
  without the code in its error, endpoints on another origin refused, an issuer that is down, and the provider in
  `adam-model-responses` turning a model's `401` into a renewed, successful call. No network, no environment variables.

## See also

ADR 0058,
[`adam-model`](../../adam-model/README.md), [`adam-model-responses`](../../adam-model-responses/README.md),
[`adam-service`](../../adam-service/README.md).

## TLS provider

The feature `aws-lc` (default) turns on reqwest's aws-lc-rs provider and `adam-model-responses/aws-lc`. A host
that installs its own provider uses `default-features = false`; see `adam-model-responses`'s README.
