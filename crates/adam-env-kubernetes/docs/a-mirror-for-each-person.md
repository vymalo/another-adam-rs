# A mirror for each person

```rust,ignore
use adam_env_kubernetes::{KubeEnvironment, PodTemplate, Settings};
use adam_workspace::Environment;

let template = PodTemplate::from_file("/etc/adam/run-pod/pod.yaml".as_ref(), "run", "/work".as_ref())?;
let settings = Settings::new("coder", "coder", "coder-0");
let environment = KubeEnvironment::connect(settings, template).await?;
environment.spawn_reaper();
// environment.ensure(&run_workspace, &progress).await? gives the session of the run.
```

## A mirror for each person
