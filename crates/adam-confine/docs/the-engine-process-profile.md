# The engine-process profile

  required `lint`). A runner that cannot make `Full` does **not** fail the job: the job says so in a warning and in its
  summary, runs the layers the runner has, and the tests that need `Full` are skipped and named (a skip is printed as a CI
  annotation). So a green `sandbox` job proves `Full` only when it did not warn.
* The `test-util` feature adds `SandboxPolicy::without(Guard)` and `with_bwrap`, for the tests only.

```rust
use adam_confine::{Network, NetworkSwitch, SandboxPolicy, sandbox_best_effort};
use adam_workspace::Confine;

let net = NetworkSwitch::new(Network::Off);
let sandbox = sandbox_best_effort(SandboxPolicy::new("/work", "/app-temp").with_network(net.clone()));
if sandbox.isolation().is_full() { /* offer the never-ask mode */ }
```

## The engine-process profile
