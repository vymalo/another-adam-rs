# Contribute

| Page | When |
|---|---|
| [Contributing](../../CONTRIBUTING.md) | pick an issue, build, test, open a pull request |
| [Contribute](../how-to/contribute.md) | the way through the contributing pages |
| [Install the adam skills](../how-to/install-the-adam-skills.md) | the skills in your repository |
| [Testing](../how-to/testing.md) | run or add tests, end-to-end scripts, the chart check |
| [Security](../../SECURITY.md) | report a vulnerability privately |
| [The benchmark harness](../../bench/README.md) | adam-coder against OpenCode, with a spend cap |

## Writing these docs

- One mode per page: tutorial, how-to, reference or explanation ([Diátaxis](https://diataxis.fr/), ADR 0100). Text of another mode moves and a link replaces it.
- Short pages, answer first. Tables and diagrams over prose; a link instead of a copy.
- A process gets a Mermaid pair: a `sequenceDiagram` and a `stateDiagram-v2`.
- A behaviour change updates its page in the same pull request.
- Third-party facts are marked *verified* (date, source) or *unverified*.
- Evidence and procedures go on the agent page of the same path in [`.agents/docs/`](../../.agents/docs/README.md) (ADR 0079).

More: [write these docs](../how-to/write-these-docs.md).
