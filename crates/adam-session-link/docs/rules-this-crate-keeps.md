# Rules this crate keeps

| `MessageSigner`, `MessageVerifier`, `Directory` | the host's traits: the key, the same-person check, and the place registry |

## Rules this crate keeps

- **A closed enum stays closed**: `AdapterKind`, `Kind`, `FailClass`, `FailReason`.
- **An error carries a class** (`adam_error::Classify`): a failed send is `Transient`.
- **No driver type in a trait signature** (rule 2), and no key, no signed byte, no private format.
- The registry's lock is a `std` one, held for a map lookup only, never across an `await`.

## The testkit

[`adam-session-link-testkit`](../../adam-session-link-testkit/README.md) holds
`session_link_conformance!`, the suite every adapter must pass, and a `BrokenLink` that breaks each
rule on purpose once so the suite is shown to catch it.
