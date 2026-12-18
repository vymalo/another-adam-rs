# Contributing: conventions

Part of [contributing](../contribute.md).

- **Conventional Commits:** `feat(scope): ...`, `fix`, `docs`, `test`. A pull request is squashed, so its **title** is
  the commit on main, and release-please reads it for the version and changelog ([releases](../releases.md)). The
  `Commit Lint` check refuses anything else. `git config core.hooksPath .githooks` runs the same check
  (`tools/commit-lint.sh`) on commit, and refuses staged Rust code that `cargo fmt --all --check` would change.
- **Decisions are ADRs**, in the maintainers' private context repository as `adr/another-adam-rs/NNNN-kebab-title.md`.
  Take the next number, head it `# NNNN. Title` and `Status: **Accepted** (date)`, and add a row to the folder's index.
  Change one with a dated *Amended* note, never silently. Use *Proposed* until the owner confirms.
- **Mark facts** about third parties, and about what has been tried, as *verified* (date and source) or *unverified*.
- **Docs stay short and true:** [writing docs](../write-these-docs.md). A change that alters behaviour updates its page
  in the same pull request. Comments in code only where the reason is not obvious.
- **Every crate has a `README.md`** next to its `Cargo.toml`, updated with any change to its API, variables or tests.
  `docs-check` fails on a missing one.
- **A new required trait method breaks implementers:** say so in the pull request and the crate README.
- **Secrets** are never in files or logs. Do not edit `image.tag` in `deploy/coder/values.yaml`: the coder workflow
  bumps it.
