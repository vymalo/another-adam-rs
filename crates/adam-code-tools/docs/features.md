# Features

| Feature | What |
|---|---|
| `test-util` | `find::search_files_in`, `files::read_in`, `files::write_in`, `files::edit_in`, `GitAt::plain(dir)` (discover the repository from the directory), `GitAt::refused(dir)` and `GitAt::refused_at(root)`, for the tests of a crate that uses the tools; off by default. **Only ever a dev-dependency**: `plain` finds the repository through the `.git` a run's commands write, which the pin exists to prevent |

## Tests
