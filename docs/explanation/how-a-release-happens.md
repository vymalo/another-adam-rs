# How a release happens

adam-rs releases the way vaam-apps/vpay does (ADR 0084). Every merge to `main` builds a `sha-<7>` image for
development. A release is a version `X.Y.Z`, cut on purpose: one number for every crate, the image and the chart.
Production deploys releases only. To pin and check one: [deploy and check a release](../how-to/releases.md). Names:
[release artifacts](../reference/release-artifacts.md). For agents: [files, invariants, evidence](../../.agents/docs/how-to/releases.md).

![From a merge on main to a signed image, archives and a tap pull request](how-a-release-happens/pipeline.svg)

Never write a release pull request by hand; merge it when you want the version it names. A stopped release (the
image job failed, or a check refused) is fixed and `release.yml` re-run.

* [The version number](how-a-release-happens/the-version-number.md)
* [How the binary reaches Homebrew](how-a-release-happens/how-the-binary-reaches-homebrew.md)
