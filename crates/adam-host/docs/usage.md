# Usage

```rust
use std::time::Duration;
use adam_host::{Host, Role};

// The host owns the variable name. None or blank means `all`.
let role = Role::from_optional(std::env::var("ROLE").ok().as_deref())?;

let host = Host::new(role)
    // Control plane: the front and the state changes users ask for.
    .control_plane("http", |stop| async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(stop.cancelled_owned())
            .await
            .map_err(Into::into)
    })
    // Workers: the loops that claim and run work.
    .worker("dispatcher", |stop| async move {
        runtime.run_worker(stop.cancelled_owned()).await.map_err(Into::into)
    })
    .control_plane_drain(Some(Duration::from_secs(10)))
    .worker_grace(None);

let health = host.health(); // serve it on /readyz, or ignore it
host.run(sigterm()).await?; // the host passes its own shutdown future
```

The same code serves `ROLE=control-plane`, `ROLE=worker` and the default `all`.

With clap, the role is a flag: `#[arg(long, env = "ROLE", value_enum, default_value_t)] role: Role`
(the values are `all`, `control-plane` and `worker`).
