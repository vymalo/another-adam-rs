# adam-session-link: what is here

| Item | What |
|---|---|
| `SessionId`, `ProcessId`, `DeviceId`, `NetworkHint` | validated ids: non-empty, at most 128 bytes, no control character. The person is never in a `SessionId`: it comes from the certificate |
| `Place` | where a session runs: process, device, network hint, as the host knows them |
| `SessionMessage` | id, from, to, seq, in_reply_to, sent_at, expires_at, kind, body. The body is at most 64 KiB; bigger is an artifact reference |
| `Kind`, `AdapterKind`, `FailClass`, `FailReason` | closed on purpose (rule 3): a new variant fails to compile in every host |
| `SessionLink`, `LinkAdapter` | the port, and an adapter's route (`kind`, `can_reach`). `DynSessionLink` is the port behind one `Arc` |
| `InProcessLink` | both sessions in one process: a registry of subscribers, an ack per delivery, the id table. The router's first route |
| `Router` | one `SessionLink` over the host's adapters, **nearby first** (in-process, peer, relay). Each applicable adapter in turn. The whole attempt is bounded by `send_deadline` (30 s) |
| `DeliveryFailed` | the `session.delivery_failed` notice a sender's inbox gets when its caller is gone (row 427). C11 (ANR-1725) wires it into the loop |
| `MessageSigner`, `MessageVerifier`, `Directory` | the host's traits: the key, the same-person check, the place registry |
