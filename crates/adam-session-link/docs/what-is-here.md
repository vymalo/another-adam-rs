# What is here

A **session is a chain of rounds**, and a notification is never the truth (rule 5): the receiver's
committed inbox is. The sender keeps **no outbox** past the call; a second route may deliver twice,
and the receiver's adapter drops a repeat by `(from, id)` until the message's `expires_at` plus a
margin ([`SeenIds`]). The edge's replay store is separate and stops a replayed signature.

## What is here
