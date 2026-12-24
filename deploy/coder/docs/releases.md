# Image tag and releases

**Development.** `.github/workflows/coder.yml` bumps `image.tag` on every green build of main (`cargo xtask chart bump-tag`, also a dry run on pull requests). The image takes the commit as `ADAM_BUILD_REVISION`. The card's `version` ends in `+<sha7>` and `build/v1` gives the commit and the agent files' digest (ADR 0028), so tag and card agree.

**Release.** `vX.Y.Z` publishes the chart as `oci://ghcr.io/vymalo/another-adam-rs/charts/coder` at `X.Y.Z` with `image.tag: X.Y.Z`, set in the packaged copy, never in `values.yaml`. `Chart.yaml` `version` and `appVersion` are release-please's ([releases](../../../docs/how-to/releases.md), ADR 0084).

Production pins `image.tag: X.Y.Z@sha256:<digest>`. `cargo xtask chart render-goldens` rewrites the five goldens; a release does that on its branch, because the chart version is in two labels of every object.

Back to [the chart](../README.md).
