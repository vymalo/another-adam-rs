# What is here (2)

| Item | What |
|---|---|
| `SessionId`, `ProcessId`, `DeviceId`, `NetworkHint` | the ids, validated (non-empty, at most 128 bytes, no control character). The person is never in a `SessionId`: it comes from the certificate |
| `Place` | where a session runs: process, device and network hint, as the host knows them |
| `SessionMessage` | id, from, to, seq, in_reply_to, sent_at, expires_at, kind, body (at most 64 KiB; bigger is an artifact reference) |
| `Kind`, `AdapterKind`, `FailClass`, `FailReason` | closed on purpose (rule 3): a new variant fails to compile in every host |
| `SessionLink`, `LinkAdapter` | the port, and the route an adapter adds (`kind`, `can_reach`); `DynSessionLink` is the port behind one `Arc` |
| `InProcessLink` | both sessions in one process: a registry of subscribers, an ack per delivery, the id table. The first route the router tries |
| `Router` | one `SessionLink` over the host's adapters: **nearby first** (in-process, peer, relay), each applicable adapter in turn, the whole attempt bounded by `send_deadline` (30 s, the proposal's floor) |
| `DeliveryFailed` | the `session.delivery_failed` notice a sender's inbox gets when its caller is gone (row 427); C11 (ANR-1725) wires it into the loop |
