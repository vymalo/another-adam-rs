# The allow-list and the address rules

The list matches names:

- `example.com` is that host only.
- `.example.com` is every subdomain, at any depth, and **not** `example.com`. List both when you want both.
- Name a registrable domain (`.example.com`), never a bare `.com`.

Address rules are a table in `src/ip.rs`, with a test for the edges of each range. Never connected to:

| Range | Range |
|---|---|
| `0/8`, `10/8`, `127/8` | `192.0.0/24`, `192.0.2/24`, `192.88.99/24` |
| `100.64/10`, `169.254/16` | `192.168/16`, `198.18/15`, `198.51.100/24` |
| `172.16/12` | `203.0.113/24`, `224/4`, `240/4` (with broadcast) |

Then every range of `EGRESS_DENY_CIDRS`.

**Every IPv6 address is dropped.** An IPv4-mapped one (`::ffff:10.0.0.1`) is judged by the address inside it first, so a later IPv6 option starts from a function that cannot forget it.

Back to [adam-egress](../README.md).
