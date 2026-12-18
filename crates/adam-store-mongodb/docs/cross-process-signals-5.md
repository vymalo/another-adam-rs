# Cross-process signals (5)

  `state.messages.0.role` is still a valid query path. The store replaces a NUL with U+FFFD before
  the codec (`adam_core::storable`), so the NUL escape is for data written before ADR 0051 and for
  direct users of the codec.
* The `Store` implementation: call `migrate()` once at boot. It replaces a NUL
  with U+FFFD before the codec (`adam_core::storable`), as every adapter does
  (ADR 0051).
