# Roadmap: needs more time, and next

Part of the [roadmap](../../ROADMAP.md).

## Needs more time

| What | Why it is big |
|---|---|
| The first live run of the coder | a real model, GitHub and cluster at once, each with unknowns (wire shapes, a GitHub App on every account, a CNI that enforces the network policy), plus the platform's operator and the orchestrator |
| A coder safe for many people (#119, #121, #122, #123) | four linked pieces; identity depends on the orchestrator (ADR 0072) |
| The coder at scale (#127, the store service, replication) | a sized, backed-up, pruned database, and a load test that names the real limit first |
| The memory (ADR 0081) | the paired study needs a real model |
| The run's observability (ADR 0075) | a pipeline that must say nothing about a person: the redaction rules are the work |

## Next

1. Check the `v0.35.0` release run. The owner decides on re-publishing `v0.26.0` and `v0.27.0`. Then `cosign verify` a release.
2. Run the Homebrew path for real: merge the tap pull request, then `brew install vymalo/tap/adam-agent` on a clean machine.
3. Run the person's envelope and binding through a real gateway (#102). A COSE envelope is accepted; a compact JWS is refused.
4. Run the coder once against a real model and GitHub (#102), with the bench.
5. Finish #121 (it waits on the orchestrator's lease), then build #122.
