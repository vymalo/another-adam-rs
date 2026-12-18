# adam-host: usage

```rust
use std::time::Duration;
use adam_host::{Host, Role};

// None or blank means `all`.
let role = Role::from_optional(std::env::var("ROLE").ok().as_deref())?;

let host = Host::new(role)
    .control_plane("http", |stop| async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(stop.cancelled_owned())
            .await
            .map_err(Into::into)
    })
    .worker("dispatcher", |stop| async move {
        runtime.run_worker(stop.cancelled_owned()).await.map_err(Into::into)
    })
    .control_plane_drain(Some(Duration::from_secs(10)))
    .worker_grace(None);

let health = host.health();
host.run(sigterm()).await?;
```

The same code serves `ROLE=control-plane`, `ROLE=worker` and the default `all`. With clap, use `#[arg(long, env = "ROLE", value_enum, default_value_t)] role: Role`.
