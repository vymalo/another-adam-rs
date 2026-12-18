# Catalogue rules

- **Versions:** a major version is its own API entry and anchor path (`/v1`, `/v2`), in the path and the `title`. No version
  member. A retired version leaves in the release that retires it.
- **Authentication:** the catalogue says nothing about it. A caller reads that from the API's docs and its `401`. It lists
  links, never data.
- **What it lists:** the APIs a caller reaches at this origin, never an operator path. The load check refuses a link with a
  path segment `admin`, `internal`, `metrics`, `debug`, `pprof` or `actuator`, or with credentials or a fragment. An anchor
  carries no query.
