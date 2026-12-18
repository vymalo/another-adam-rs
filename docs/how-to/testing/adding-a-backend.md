# Testing: adding a backend

Part of [testing](../testing.md).

Implement `Store` and add `adam_store_testkit::store_conformance!(make_store);`. Add `blob_conformance!` when it keeps
blobs, `body_conformance!` when it keeps bodies, and `worker_leases_conformance!` when it implements
`release_worker_leases`. A new `Notifier` runs `adam_notify_testkit::notifier_conformance!(make_pair);` (the
PostgreSQL one needs `ADAM_TEST_POSTGRES_URL` as a superuser, for its reconnect test). See
[store adapters](../../reference/store-adapters.md).
