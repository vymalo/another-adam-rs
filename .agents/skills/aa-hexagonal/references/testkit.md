# The conformance testkit

One suite per port, in the ports crate behind a `testkit` feature. Every adapter runs it,
the in-memory one too. The in-memory adapter is for tests and never reaches a root.

```rust
#[cfg(feature = "testkit")]
pub mod testkit {
    pub fn conformance<R: RenderPdf>(make: impl Fn() -> R) {
        let port = make();
        let stop = Cancel::new();
        assert!(port.render(&ask(1), &stop).is_ok());

        stop.cancel();
        let err = port.render(&ask(2), &stop).unwrap_err();
        assert!(matches!(err, RenderError::Cancelled));

        assert!(matches!(port.render(&bad_page(), &Cancel::new()),
            Err(RenderError::NoSuchPage(_))));
    }
}
```

Each adapter crate:

```rust
#[test]
fn conforms() {
    testkit::conformance(|| RenderPdfCpu::new(Pool::for_tests()));
}
```

Test the facade with in-memory adapters: a cache hit skips the engines; with no GPU the
CPU answers; a cancelled ask reaches no engine. A test subscriber records spans, so the
suite also fails on a call with no `port.method` span. Spans stay local.
