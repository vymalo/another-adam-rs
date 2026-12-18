# What A2A allows

*Verified 2026-12-07* in the A2A specification at release 1.0.0 (`docs/specification.md` of `a2aproject/A2A`, commit `33e0c1a`).

- **A custom binding is allowed** (section 12): it must carry every operation, keep the data model and its meaning, and be
  documented. The signed binding is one, not an extension.
- **Binary data needs a stated encoding** (12.2). The signed binding states CBOR byte strings.
- **A custom binding is named by a URI** (5.8 and 12.7, a SHOULD), with a new URI for a breaking change. The card lists it
  as `COMPACT-COSE` today. The target names it by a URI and keeps the old name for one release.
- **Service parameters** need a stated carrier (12.3). The signed binding carries activated extensions in the input's
  `extensions` member.
- **Extensions ride unchanged** (4.6): their metadata travels inside the signed binding as in JSON.
