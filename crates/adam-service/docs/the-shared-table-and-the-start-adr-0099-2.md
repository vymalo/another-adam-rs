# The shared table and the start (ADR 0099) (2)

`config_cmd` is the `config` command both binaries share (ADR 0099, slice C3): `parse` takes the arguments after `--config`
is taken off, `run` answers on the writers it is given and returns the exit code. `config print [--sources]` shows the
configuration in force with every secret as `<redacted>`; `config print --emit-file [PATH]` writes a file with `${VAR}`
references for the environment (to `PATH`, which must not exist, or to standard output); `config check` loads the file and
runs the binary's own parser over the result, lists every problem and exits 78, or 0. A wrong command line is 64. Nothing in it
starts a logger, a listener or a connection.
