# OTel: logs

With an endpoint, `tracing` events become OTLP log records, posted by a batch processor to `{endpoint}/v1/logs`
(ANR-1348). With none, nothing is built.

**A record is allowlisted.** It carries its target, severity, the macro's message, and only the fields named in
`logs::ALLOWED`: an error's class, a run's state, a count, a declared tool or model, a worker id, an attempt number.
Any other field (a prompt, tool arguments, a path, a token) is dropped before the record exists. A test emits a prompt,
an argument and a token beside a class and asserts the exporter saw only the class.

The coder's redactor holds per-run secrets this process-level layer cannot see. The allowlist makes it unnecessary,
and it is why the bridge is adam's own layer, not a copy-everything appender.

**One target keeps more.** The target `adam_audit` (`logs::AUDIT_TARGET`) also keeps `line` and `truncated`
(`logs::AUDIT_FIELDS`): the bounded, scrubbed event the audit plugin sends. Other targets drop them. Test:
`an_audit_record_carries_its_line_and_no_other_target_does`.

**No trace context.** A record has no trace id, so a collector cannot join it to traces. The JSON log on stdout is the
join. Injecting it is ADR 0075 open question 2.

**The message is not filtered.** It is the macro's format string, so a site that formats a value into it puts the value
in the record. Eight do today (a startup warning, a panic payload, an OAuth error). Moving them into fields is its own
card.
