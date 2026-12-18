# Upgrade a deployment: the steps

Part of [upgrade an adam deployment](../upgrade-an-adam-deployment.md).

![The upgrade, from the tag you run to one task on the new pod](the-steps.svg)

1. **Name A and B.** A is the tag running. B is a [release](../releases.md) or a commit of `main` whose image exists
   (not every commit has one; a `chore(deploy): bump coder` commit changes nothing itself).
2. **Read what changed.** Commits between A and B touching `deploy`, `docker`, `bin` and `crates`; a `!` in a subject
   says it breaks. Read [the chart](../../../deploy/coder/README.md), [deploy the coder](../deploy-the-coder.md),
   [environment](../../reference/environment.md) and the README of the crate you touch. Runtime behaviour (leases,
   claims, A2A states) can change with no compile error: read the decision a commit cites.
3. **Back up the database.** The chart makes none, and an older image does not undo a migration
   ([the database](what-the-database-does.md)).
4. **Render before you roll.** `helm template` on your values fails on a combination the new chart refuses, where a
   rollout would crash-loop.
5. **Roll and verify.** `helm upgrade --install`, then [verify](../deploy-the-coder/install-and-verify.md). The agent
   card's `version` is `<crate version>+<first 7 of the commit>` (ADR 0028). Send one task.
