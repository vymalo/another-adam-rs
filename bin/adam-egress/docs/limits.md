# What it does not do

- **No TLS interception.** It sees the name and port, not the traffic. A client can name an allowed host and send another SNI to the CDN behind it (domain fronting). The proxy cannot tell.
- **No authentication.** Whoever can reach the port is a client. The network policy decides who that is.
- **IPv4 only.** A name with only IPv6 addresses is `no public address`. The network policy must deny IPv6 too.
- **No plain HTTP and no `apt`.** Run pods are not root, so it buys nothing.
- **Allowed hosts keep their own rules.** An upload to an allowed registry needs credentials a run pod does not hold.

Back to [adam-egress](../README.md).
