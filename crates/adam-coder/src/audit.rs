//! The `audit` plugin of the coder (ADR 0050, slice H6b; registered by the coder since the proof of
//! ADR 0050): every event the loop observes, one JSON line per event, in the process's log.
//!
//! The plugin is [`adam_plugin::Audit`]. The coder registers it under [`NAME`], so a folder may list
//! it in `plugins:`; a folder that does not list it runs no audit, and a name nobody registered is
//! still exit 78. It is an **observer**: it never allows, refuses or rewrites a call, so it is no
//! guard. What it records is what a guard did: a call a hook program refused is a `tool.denied`
//! line with the program's reason.
//!
//! The sink is [`LogSink`]: each line leaves as one `tracing` event of the target [`TARGET`], with
//! the line in the field `line` and the static message [`MESSAGE`]. The events are the bounded,
//! scrubbed ones the loop built, so the sink adds no secret to the log.

use std::io::Write;
use std::sync::Arc;

use adam_plugin::{Audit, Plugin};

/// The name a folder's `plugins:` uses.
pub const NAME: &str = "audit";

/// The target of the log records the sink writes, so a deployment can route them on their own.
pub const TARGET: &str = adam_otel::logs::AUDIT_TARGET;

/// The message of every record the sink writes (a record's message is static; the line is a field).
pub const MESSAGE: &str = "audit event";

/// The most bytes of one line the sink keeps. A line the loop built is bounded well below this; one
/// that is not is cut, and its record says so (`truncated`), never grows the process.
const LINE_MAX: usize = 256 * 1024;

/// The plugin as the coder registers it: [`Audit`] over a [`LogSink`].
#[must_use]
pub fn plugin() -> Arc<dyn Plugin> {
    Arc::new(Audit::new(LogSink::default()))
}

/// A writer that logs each line it is given (a line ends at `\n`) as one `tracing` event.
#[derive(Debug, Default)]
pub struct LogSink {
    pending: Vec<u8>,
    truncated: bool,
}

impl LogSink {
    fn emit(&mut self) {
        let line = String::from_utf8_lossy(&self.pending);
        tracing::info!(target: TARGET, line = %line, truncated = self.truncated, "audit event");
        self.pending.clear();
        self.truncated = false;
    }
}

impl Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        for part in buf.split_inclusive(|byte| *byte == b'\n') {
            let (body, ended) = match part.split_last() {
                Some((b'\n', body)) => (body, true),
                _ => (part, false),
            };
            let room = LINE_MAX.saturating_sub(self.pending.len());
            if body.len() > room {
                self.truncated = true;
            }
            self.pending
                .extend_from_slice(&body[..body.len().min(room)]);
            if ended {
                self.emit();
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // tests assert by unwrapping

    use super::*;
    /// Collects the records of [`TARGET`]: the line and whether it was cut.
    #[derive(Clone, Default)]
    struct Seen(Arc<adam_cell::Cell<Vec<(String, bool)>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Seen {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            #[derive(Default)]
            struct Fields {
                line: String,
                truncated: bool,
            }
            impl tracing::field::Visit for Fields {
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    if field.name() == "line" {
                        self.line = value.to_owned();
                    }
                }
                fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
                    if field.name() == "truncated" {
                        self.truncated = value;
                    }
                }
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if field.name() == "line" {
                        self.line = format!("{value:?}");
                    }
                }
            }
            if event.metadata().target() != TARGET {
                return;
            }
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.0
                .with(|seen| seen.push((fields.line, fields.truncated)));
        }
    }

    fn logged(run: impl FnOnce()) -> Vec<(String, bool)> {
        use tracing_subscriber::layer::SubscriberExt as _;
        let seen = Seen::default();
        let subscriber = tracing_subscriber::registry().with(seen.clone());
        tracing::subscriber::with_default(subscriber, run);
        seen.0.with(|seen| seen.clone())
    }

    #[test]
    fn a_line_is_one_record_however_the_writes_are_cut() {
        let records = logged(|| {
            let mut sink = LogSink::default();
            sink.write_all(b"{\"a\":").unwrap();
            sink.write_all(b"1}").unwrap();
            sink.write_all(b"\n").unwrap();
            // Two lines in one write, the second not ended: it waits for its newline.
            sink.write_all(b"{\"b\":2}\n{\"c\":3}").unwrap();
            sink.flush().unwrap();
            sink.write_all(b"\n").unwrap();
        });
        assert_eq!(
            records,
            [
                ("{\"a\":1}".to_owned(), false),
                ("{\"b\":2}".to_owned(), false),
                ("{\"c\":3}".to_owned(), false),
            ]
        );
    }

    #[test]
    fn a_line_over_the_bound_is_cut_and_says_so() {
        let records = logged(|| {
            let mut sink = LogSink::default();
            sink.write_all(&vec![b'x'; LINE_MAX + 10]).unwrap();
            sink.write_all(b"\nshort\n").unwrap();
        });
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0.len(), LINE_MAX);
        assert!(records[0].1, "the cut line says it was cut");
        assert_eq!(
            records[1],
            ("short".to_owned(), false),
            "the next line is whole"
        );
    }

    #[test]
    fn the_plugin_is_the_audit_plugin_and_decides_nothing() {
        let plugin = plugin();
        assert_eq!(plugin.name(), NAME);
        let mut arguments = serde_json::json!({"command": "git push"});
        let verdict = plugin
            .before_tool(&mut adam_plugin::HookedCall {
                tool: "run_command",
                arguments: &mut arguments,
            })
            .unwrap();
        assert_eq!(
            verdict,
            adam_plugin::Decision::Continue,
            "an observer is no guard"
        );
        assert_eq!(arguments["command"], "git push", "and it rewrites nothing");
    }

    /// An event the plugin observes reaches an OTLP log exporter, through the logs layer
    /// `adam_otel::init` composes: the record is the static `audit event` with the JSON line and
    /// the cut flag as attributes, on the audit target.
    #[test]
    fn an_audit_event_reaches_an_otlp_log_exporter() {
        use opentelemetry_sdk::logs::{InMemoryLogExporter, SdkLoggerProvider};
        use tracing_subscriber::layer::SubscriberExt as _;

        let exporter = InMemoryLogExporter::default();
        let provider = SdkLoggerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        let subscriber = tracing_subscriber::registry().with(adam_otel::logs::Logs::new(&provider));
        let event = adam_plugin::HookEvent::new(
            adam_plugin::EventKind::RunStarted,
            adam_plugin::EventHeader {
                key: "run-1/start/run.started/0".into(),
                run: "run-1".into(),
                root_run: "run-1".into(),
                agent: "chat".into(),
                at: "2026-12-14T00:00:00Z".into(),
            },
        );
        tracing::subscriber::with_default(subscriber, || {
            plugin().observe(&event).expect("the plugin observes");
        });
        let records = exporter.get_emitted_logs().expect("records");
        assert_eq!(records.len(), 1, "{records:?}");
        let record = &records[0].record;
        assert_eq!(record.target().map(|t| t.as_ref()), Some(TARGET));
        assert!(
            matches!(record.body(), Some(opentelemetry::logs::AnyValue::String(body)) if body.as_str() == MESSAGE),
            "{:?}",
            record.body()
        );
        let attribute = |name: &str| {
            record
                .attributes_iter()
                .find(|(key, _)| key.as_str() == name)
                .map(|(_, value)| match value {
                    opentelemetry::logs::AnyValue::String(v) => v.as_str().to_owned(),
                    other => format!("{other:?}"),
                })
        };
        let line: serde_json::Value =
            serde_json::from_str(&attribute("line").expect("the line")).expect("one JSON object");
        assert_eq!(line["agent"], "chat");
        assert_eq!(attribute("truncated").as_deref(), Some("false"));
    }
}
