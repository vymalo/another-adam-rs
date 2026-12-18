# Deploy and check a release

To deploy a release, pin its image by digest and install its chart. To trust it, [check its signatures](releases/check-a-release.md).
How a release is cut: [how a release happens](../explanation/how-a-release-happens.md). Names:
[release artifacts](../reference/release-artifacts.md). For agents:
[the procedure and evidence](../../.agents/docs/how-to/releases.md). The newest release whose run passed in full is
`v0.25.0` (2026-12-07); see [before you rely on this](releases/set-up-once.md#before-you-rely-on-this-page).

| You run | Pin | Moves when |
|---|---|---|
| production | the image `X.Y.Z@sha256:<digest>`, the chart `X.Y.Z` | you change the pin |
| a development cluster following `main` | `sha-<7>`, or the chart from `main` | the bump commit lands ([upgrade](upgrade-an-adam-deployment/how-the-tag-moves.md)) |

```sh
helm install coder oci://ghcr.io/vymalo/another-adam-rs/charts/coder --version X.Y.Z \
  -n another-agentic-system -f my-values.yaml \
  --set image.tag=X.Y.Z@sha256:<digest>
```

The digest is in the release run's summary, or [read it from the registry](../../.agents/docs/how-to/releases.md#read-a-releases-digests).
The chart's `image.tag` is already `X.Y.Z`; the `--set` adds the digest, so a tag moved by hand cannot change what runs.
