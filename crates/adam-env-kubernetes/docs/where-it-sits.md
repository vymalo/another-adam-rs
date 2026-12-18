# Where it sits

An **implementation** of the `Environment` port, swapped at build time (a binary composes it, no plugin). It is the
only one that makes anything: the other is `Local`, the caller's own container (ADR 0052 removed the third,
`adam-devcontainer`). It depends on `adam-workspace` for the port and on
`kube` for the cluster: it speaks to the API server itself and runs no command to do it. The coder composes it when
`RUN_ENVIRONMENT=kubernetes` (see [its README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#a-pod-of-its-own-for-each-run)); the default is the
coder's own container, so nothing changes for a deployment that does not opt in.
