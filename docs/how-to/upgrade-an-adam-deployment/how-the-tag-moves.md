# Upgrade a deployment: how the tag moves

Part of [upgrade an adam deployment](../upgrade-an-adam-deployment.md).

A **release** is `X.Y.Z`: the image `ghcr.io/vymalo/another-adam-rs/coder:X.Y.Z` and the chart
`oci://ghcr.io/vymalo/another-adam-rs/charts/coder` at the same version, signed, with a changelog
([releases](../releases.md)). A **development** image is `sha-<7>`, from a commit of `main`. CI pushes it after its smoke
tests pass, then commits `chore(deploy): bump coder to sha-<7>` to the chart's `image.tag`.

| You | The tag moves when |
|---|---|
| pin a release, `X.Y.Z@sha256:<digest>` (production) | you change the pin, after reading the changelog between the two versions |
| render the chart from `main` | the bump commit lands: the next `helm upgrade` takes it, so you did not choose the moment |
| pin a `sha-<7>` in your values | you change that line, after reading what is between the commits |

Pin, and in production pin a release. Between releases read `CHANGELOG.md`; between commits, the history, decisions and
READMEs. A new registry package is private until its owner publishes it: check an anonymous pull first.
