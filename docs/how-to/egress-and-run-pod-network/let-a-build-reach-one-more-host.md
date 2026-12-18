# Egress: let a build reach one more host

Part of [the egress proxy and the network of run pods](../egress-and-run-pod-network.md). Values: [the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#the-egress-proxy). Decision: ADR 0042.

1. Read the proxy's log: it names the refused host.
2. Add it to `runPods.egressProxy.extraAllow`. `example.com` is that host; `.example.com` is every subdomain, **not**
   the apex: list both for both. Never a suffix such as `.github.io`. The chart refuses a wildcard, URL, port, IP
   address or bare `.com`.
3. `helm upgrade`. The allow-list is read at start, so the proxy rolls; run pods need not be remade.
4. Run the build again.

`extraAllow` survives a change of the chart's defaults; `allow` replaces them. The defaults are the registries and
git hosts of npm, PyPI, crates.io, Go, GitHub and pub.dev.

**A target inside the cluster** (a gateway, a mirror) is not for the proxy: add an egress rule to
`runPods.networkPolicy.extraEgress` and its name to `runPods.egressProxy.extraNoProxy`. **A registry on plain HTTP** is
the same: the proxy answers `403` to anything but `CONNECT`.

Without run pods none of this applies: commands run in the coder's container, with the coder's network.
