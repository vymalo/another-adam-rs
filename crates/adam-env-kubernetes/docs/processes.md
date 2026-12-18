# Processes

`prepare(spec)` returns a `PreparedCommand` whose program is `adam-kube-exec` (`Settings::exec_client`),
with `--namespace`, `--pod`, `--container`, `--adam-exec`, one `--env NAME=VALUE` per visible variable
(plus `GIT_CONFIG_*` for `safe.directory`), one `--unset NAME` per hidden name, the mode (`run` for an argv,
`shell` for a command line), the exec id, the working directory and the command words. Each word is its own
argument all the way to `adam-exec`; nothing is quoted and no shell reads it, except in `shell` mode.

The client starts with an empty environment plus `Settings::client_env` (`KUBERNETES_SERVICE_*`,
`KUBECONFIG`, `HOME`, `PATH`), so none of the coder's secrets reach it. A `cwd` outside the run's workspace,
an empty argv, a non-UTF-8 word or a bad variable name is `EnvError::Refused`.

`kill(exec)` runs `adam-exec kill <id>` in the pod (process, descendants, group) and never fails; it logs
what it cannot do. Closing the client does not stop the command, so the caller kills the client **and** calls this.
