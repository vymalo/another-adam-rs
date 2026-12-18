# Commands that keep running

A command such as `start_command` (a development server) writes into the same file as it prints, line by line, after scrubbing secrets. A record `<id>.cmd` sits beside it.

![A background command starts, runs, then exits, is stopped, or is marked gone.](img/command-states.svg)

* **The owner.** The coder holds the process. The worker that started it owns it and writes a beat into the record at every sweep (`BACKGROUND_SWEEP_SECS`).
* **Other workers.** They see it through the record and stop it by writing a stop request that the owner's sweep carries out.
* **Who stops it.** The agent's step when the root run is done or failed, or a run parks on the person. The sweep for a run that is over or cancelled. The janitor before it releases a workspace. `stop_all` when the worker stops. A cancel commits `Failed` and never calls the step.
* **Process groups.** A group is killed whatever ended the leader. What a run starts ends with the run. A process that leaves its group with `setsid` is the exception.
* **Settling.** The janitor kills by pid and group what the records name, and marks them gone.

Lifecycle details: [The coder agent](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#commands-that-keep-running).
