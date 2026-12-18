# Bounds

ADR 0081
decisions 2 to 5 and 10; slices M1 and M2a (the L2 port and its kit; the L2 adapters are M2b). The `Evidence`
port is slice S2, and the pure promotion rule slice S3, and the `Reviewer` port slice S4, of ADR 0093.

## Bounds

`Limits::default()` is the ADR's: 64 problems per scope, 16 attempts per problem, 1 KiB a text
field, 200 characters a root cause, and 16 anchors an attempt (the ADR bounds every list but names
no anchor count; this slice's value is 16).

A write that would break a bound is **refused**, not evicted, so the caller sees it. A sweep removes
the attempts recorded before its cutoff and the problems it leaves empty, which frees the room
again. Recall serves the freshest problem first.
