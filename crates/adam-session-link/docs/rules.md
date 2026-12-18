# adam-session-link: rules

- A closed enum stays closed: `AdapterKind`, `Kind`, `FailClass`, `FailReason`.
- An error carries a class (`adam_error::Classify`). A failed send is `Transient`.
- No driver type in a trait signature, and no key, signed byte or private format.
- The registry is an `adam_cell::Cell` (ADR 0101), used for a map lookup and never held across an `await`.
