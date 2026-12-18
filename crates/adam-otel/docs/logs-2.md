# Logs (2)

**A record is allowlisted.** It carries its target, its severity, the message the macro wrote, and only the fields
named in [`logs::ALLOWED`] — an error's class, a run's state, a count, a declared tool or model, a worker id, an
attempt number. Every other field the event carries (a prompt, a tool's arguments, a path, a token) is dropped before
the record exists, so it cannot reach an exporter even by accident. The test emits an event with a prompt, an
argument and a token beside a class, and asserts the exporter saw the class and neither of the other three.

**One target keeps more.** A record of the target `adam_audit` (the audit plugin, [`logs::AUDIT_TARGET`]) also keeps the
fields `line` and `truncated` ([`logs::AUDIT_FIELDS`]). The line is the bounded, scrubbed event the loop built, and
sending it is what the plugin is for. On any other target these fields are still dropped. The test is
`an_audit_record_carries_its_line_and_no_other_target_does`.

**No trace context.** A record carries no span's trace id, so a collector cannot join it to the traces this same
`Otel` exports; the JSON log on stdout remains the join. Whether to inject the current span's context is ADR 0075
open question 2's decision, not this card's.
