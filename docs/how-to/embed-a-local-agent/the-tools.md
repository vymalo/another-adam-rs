# Embed a local agent: the tools

Part of [embed a local agent](../embed-a-local-agent.md).

The eleven tools are the coder's `adam-code-tools` bodies: `read_file`, `read_files`, `list_files`, `find_files`,
`search_files`, `write_file`, `edit_file`, `apply_patch`, `run_command`, `run`, `read_output`. Schemas and doc
comments are the coder's. The coder's `repo` argument is dropped: a `PersonDir` is one place.

The three that look around (`list_files`, `find_files`, `search_files`) read at once, with no question, and stay in the directory. `..`, an absolute path, `.git` and a link that leads out are refused, and a link is never followed. A page is bounded: a listing 200 entries, a search 20,000 files and 256 MiB read, 30 seconds.

* In a git repository, `find_files` and `search_files` skip what git ignores.
* Otherwise the directory is walked, skipping only `.git`; a walk past 200,000 files or 50,000 directories is an error
  that says to narrow `path`.
* A walk reads no ignore rules, so a folder that is no repository shows the model every file. The person picks the
  folder, and the app says so.
