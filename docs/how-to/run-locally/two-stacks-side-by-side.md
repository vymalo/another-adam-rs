# Run locally: two stacks side by side

Part of [run it locally](../run-locally.md).

`compose.yaml` pins no project `name:`: Compose names the project after the checkout's directory, so each git worktree
gets its own containers, network and volumes. `docker compose down -v` in one removes only its own volumes.

Host ports are shared, so start the second stack on others:
`POSTGRES_PORT=15432 MONGODB_PORT=37017 CODER_PORT=18080 docker compose up -d --wait`.
`cargo xtask check compose-project` (also in CI) checks that two checkouts give two names.
