# Push notifications

The `Store` keeps the configs and each one's delivery progress (`push_put`, `push_list`, `push_delete`, `push_claim_due`, `push_commit`; see [`adam-core`](../../adam-core/README.md)). `StorePushStore` maps the `adam_a2a::push::PushStore` port onto them: `TaskPushNotificationConfig` and `PushCursor` as opaque JSON. The agent name scopes the claims, so two agents sharing a database never deliver each other's.

- A stored config that cannot be read is given up on (`GaveUp`, "the stored configuration cannot be read") and never returned.
- A cursor that cannot be read starts over (at least once).

Run beside the server (`adam-service` does, in the control plane):

```rust
PushSupport::new(Arc::new(backend.push_store()), policy)
    .deliverer(Arc::new(backend), options)
```

Mechanism, guarantees and lifecycle: [`adam-a2a`](../../adam-a2a/README.md) and ADR 0030.
