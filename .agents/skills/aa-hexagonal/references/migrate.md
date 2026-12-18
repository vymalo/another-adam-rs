# Move a crate into the shape

To move one crate, you need its tests green on `main`. One crate is one pull request.

1. Give the crate its ring in `Cargo.toml`. Run `rings.mjs` and list what it reaches.
2. Find its ports: each call to a clock, a file, a socket, a database, a process or the
   environment. Name a port for each kind of work, not for each driver.
3. Write the testkit for one port and the in-memory adapter. See the testkit fail on a
   behaviour the old code has and the in-memory adapter lacks; then make it pass.
4. Wrap the old code as an adapter. Run the testkit against it.
5. Put the facade in front when there is more than one engine or a cache.
6. Move the choice of adapters to the root, through a builder.
7. Replace `unwrap`, `anyhow` and environment reads with the port's error and the root's config.
8. Add the span to each port call, and a benchmark if the path is hot.
9. Turn on the crate's lints and add the crate to the checks. Run the repository's own checks.

If the crate's public API changes, say so in the pull request: other crates or repositories
may pin it. Never change a wire value, a stored format or a metric name in a move.
