# Plugins (2)

* **What it does.** It is `adam_plugin::Audit` over `audit::LogSink`. Each observed event is one JSON line in the process's
  log. The target is `adam_audit` (`audit::TARGET`), the message is the static `audit event`, and the line is the field `line`.
  The field `truncated` is `true` when a line past 256 KiB was cut. The events are the bounded, scrubbed ones the loop built.
  The `chat` profile registers the same plugin.
* **OTLP.** With `OTEL_EXPORTER_OTLP_ENDPOINT` set, the logs layer of `adam-otel` also exports the record, with `line` and
  `truncated` as attributes (`adam_otel::logs::AUDIT_TARGET` is `audit::TARGET`). With no endpoint the process log is the only sink.
* **What it does not do.** It is an observer. It never allows, refuses or rewrites a call, so losing it neither lets a call
  through nor stops one. What it records is what a guard did: a call a hook program of `ADAM_HOOKS_FILE` refused is a
  `tool.denied` line with the program's reason.
* **No variable.** There is no new key; `RUST_LOG` decides whether `info` lines reach either sink.
* **Tests.** `src/audit.rs` covers the sink: one record per line, a cut line says so, the plugin decides nothing. `tests/plugins.rs` has `a_folder_may_list_the_audit_plugin`,
