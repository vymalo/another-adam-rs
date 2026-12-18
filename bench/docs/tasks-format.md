# The task format

Part of the [tasks](tasks.md) guide.

```
<id>/instruction.md        the statement
<id>/task.toml             [agent] network_mode = "none"; [verifier] network_mode; [environment] cpus, memory_mb,
                           optional docker_image and workdir; optional [metadata] repo, language
<id>/environment/          a Dockerfile whose first FROM names the image (or docker_image in task.toml)
<id>/tests/test.sh         writes /logs/verifier/reward.txt: 1 pass, 0 fail
<id>/solution/             the gold change as a *.patch (used by the environment check only)
```

The validator refuses a task with a part missing or an image not pinned by digest. It refuses an agent network mode other than none (`no-network` is read as none). It also refuses a `task.toml` it cannot read: `bench/lib/toml.mjs` takes the subset the format uses and names the line. Upstream names images by tag. `bench tasks check` resolves each tag to a digest and keeps it in `$BENCH_HOME/tasks/pins.json`; the pin is what a task runs by.

Sources and the `tasks` block: [sources](tasks-sources.md).
