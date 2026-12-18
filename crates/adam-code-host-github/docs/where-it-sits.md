# Where it sits

An adapter crate, like `adam-store-postgres`. It depends on `adam-workspace` for the traits and the plain
types; `adam-workspace` does not depend on it. The coder ([`adam-coder`](../../adam-coder/README.md)) is the
one consumer: it builds the `GitHub` host and, when the deployment names a GitHub App, a `GitHubApp`.

## API
