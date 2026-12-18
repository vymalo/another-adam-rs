# Images

  `a_folder_that_lists_no_plugin_runs_none`, `a_name_nobody_registered_is_an_invalid_configuration` and
  `the_audit_line_of_a_refused_push_names_the_tool_and_the_reason`. `an_audit_event_reaches_an_otlp_log_exporter` (in `src/audit.rs`) uses an in-memory exporter. `dev/hooks-e2e.sh` runs it on the dev stack.
* **The dev stack's veto.** `tests/dev_hooks.rs` runs `dev/hooks/no-git-push.sh`, the program of `ADAM_HOOKS_FILE` on the
  dev stack, through the real adapter (`adam_service::HooksSettings`). Every way to push (`commit_and_push`,
  `publish_scratch`, a `run_command` or `run` that names `git` and `push`) gets a refusal with a reason. Other calls go on.
  The arguments of a call cannot steer the program. A program that is not there does not start the process.

## Images
