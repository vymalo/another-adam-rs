# Hook programs

A deployment may run programs that decide what the coder may do, such as one that refuses `git push` ([protocol](../../../docs/reference/hooks-protocol.md), ADR 0050 slice P3). Off by default. To turn them on, make a ConfigMap with the hooks file and every program it names, then:

```yaml
config:
  hooks:
    configMap: my-hooks        # existing, in the release's namespace
    file: hooks.json           # its key for the hooks file (default)
    allowPrograms: true        # HOOKS_ALLOW_PROGRAMS
```

The chart mounts it read-only at `/etc/adam/hooks` with mode `0555` and sets `ADAM_HOOKS_FILE`. A relative `command` resolves against that directory, outside the agent's folder and the workspace, where a repository could plant a file. Put no secret in it. Only worker roles get the mount.

The chart refuses a ConfigMap without the switch, the switch without a ConfigMap, a file key with a slash, and `ADAM_HOOKS_FILE` or `HOOKS_ALLOW_PROGRAMS` in `config.extraEnv`. A program that cannot start stops the coder (exit 78).

Back to [the chart](../README.md).
