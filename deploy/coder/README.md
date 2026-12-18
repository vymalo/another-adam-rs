# coder chart

The coder agent (the `coder` profile of `adam-agent`) as one StatefulSet (`topology: combined`, default) or a front Deployment plus a worker StatefulSet (`topology: split`). It has its own CloudNativePG database or an existing one.

The image (`docker/coder/Dockerfile`) holds five static `x86_64-unknown-linux-musl` binaries with `mimalloc` (ADR 0053): `adam-agent`, `adam-kube-exec`, `adam-egress`, `adam-git-sandbox`, `adam-git`. The chart sets `ADAM_PROFILE=coder` (ADR 0109); a `chat` setting in the same environment is exit 78.

```sh
helm lint deploy/coder
helm template coder deploy/coder --namespace another-agentic-system
sh deploy/coder/tests/render-check.sh            # the guarantees, asserted on the render
helm template coder deploy/coder --set topology=split
helm template coder deploy/coder -f deploy/coder/examples/production.values.yaml
```

- [Objects the chart renders](docs/objects.md) and [its ConfigMaps](docs/config-maps.md)
- [Image tag and releases](docs/releases.md)
- [A private CA](docs/private-ca.md)
- [The pod's signing leaf](docs/leaf.md)
- [The check of a call on `/rpc`](docs/rpc-check.md) and [who the person is](docs/person.md)
- [Where a run's commands run](docs/run-commands.md)
- [Secrets](docs/secrets.md)
- [Hook programs](docs/hooks.md)
- [One main process per memory folder](docs/memory-folder.md)

Topology, database, model settings, run pods and known risks: [last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md).
