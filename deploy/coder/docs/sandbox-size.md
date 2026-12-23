# How to let the coder pass a sandbox size rule

The coder's card declares the limits of the run container ([what it says](../../../crates/adam-a2a/docs/sandbox-declaration.md)). A client with a sandbox size rule refuses an agent whose limit is absent or over the rule.

Run pods are off by default. Commands then run in the coder's own container, the card says `local`, and any size rule refuses the coder.

With run pods on, the chart sets a memory limit (`2Gi`) and **no CPU limit**. So a CPU rule still refuses the coder until you set one:

```yaml
runPods:
  enabled: true
  resources:
    limits:
      cpu: "2"
      memory: 2Gi
```

Upgrade the release. The coder reads the template at start, so its pod restarts and the card then says `cpuMillis: 2000`. The CPU guard, when on, measures against this limit.

With `topology: split` the control plane serves the card. It reads no pod template, so the card declares nothing and any size rule refuses the coder.

A default that a namespace `LimitRange` adds is not seen. Set the limit in the values.

Back to [the chart](../README.md).
