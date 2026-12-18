# Processes (2)

`prepare(spec)` returns a `PreparedCommand` whose program is `adam-kube-exec` (`Settings::exec_client`) with the arguments
`Invocation::to_args` makes: `--namespace`, `--pod`, `--container`, `--adam-exec`, one `--env NAME=VALUE` for each variable of
the spec that is not hidden (and `GIT_CONFIG_*` for `safe.directory`), one `--unset NAME` for each name the spec hides, the
mode (`run` for an argv, `shell` for a command line), the exec id, the working directory and the words of the command, each
with the `:` in front that `adam-exec` removes. Every word is its own argument all the way to `adam-exec`; nothing is quoted
and no shell reads it, except in `shell` mode. The program starts with an empty environment (`env_clear`) and only the
variables of `Settings::client_env` (`KUBERNETES_SERVICE_HOST`, `KUBERNETES_SERVICE_PORT`, `KUBECONFIG`, `HOME`, `PATH` of the
coder's, those that are set), so none of the coder's secrets reaches the client. A `cwd` outside the run's workspace, an
empty argv, a non-UTF-8 word and a variable name that is not one are `EnvError::Refused`.
