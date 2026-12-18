# How a release happens: the version number

Part of [how a release happens](../how-a-release-happens.md).

Every pull request title is a Conventional Commit, because it is the commit `main` keeps. The type picks the number.
Before 1.0, a `feat` moves the minor (`0.6.0`); a `fix` or anything else moves the patch (`0.5.1`); a breaking change
(`feat!:`) moves the minor too. A `Release-As: X.Y.Z` footer in a commit picks another number.
