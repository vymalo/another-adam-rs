# adam-coder

Adam, the general agent of adam-rs, over A2A: it answers and explains, researches with the tools it is given, writes
documents and files, plans before it acts on a large request, and takes a coding task to a verified pull request
([ADR 0021](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0021-the-coder-is-adam-a-general-agent-that-can-code.md)). The crate, the binary and the
image keep the name `coder`.

Given "in repo X, do Y" it

1. prepares a git worktree of X in the run's workspace (`adam-workspace`; a workspace holds several repositories, and
   a task that names none starts in a **scratch project** that is published to the repository the person names later),
2. makes the change itself, call by call (`read_file`, `write_file`, `edit_file`, `apply_patch`),
3. runs the project's own checks, at most `MAX_CHECK_CYCLES` failing cycles (`SCRATCH_CHECK_CYCLES` in a scratch project),
4. commits, pushes and opens a pull request, and
5. streams progress throughout and reports the check results, the branch and the pull request as artifacts.

**Requirements.** `git` 2.42 or later in the coder image (and in the `git-sandbox` container, which runs the same image):
the snapshot a command takes scans the refs with `git for-each-ref --exclude` (2.42), and an older git makes those calls
refuse with a message that names the version.

It is durable (every model and tool step is journaled by `adam-runtime`, so a
restarted worker replays instead of repeating a side effect) and addressable
(an A2A 1.0 server from `adam-a2a`, backed by `adam-a2a-runtime`). By default one
process serves A2A and runs the workers; replicas share one Postgres. `ROLE` splits
the two halves into separate processes (see [Roles](#roles)); a control plane
needs no model or GitHub configuration.

**The tools are moving to a library.** The file and command tools become
[`adam-code-tools`](../../crates/adam-code-tools/README.md), behind a workspace port, in steps
([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md), decision 7). Moved so far: running a
command (`tools::shell`), its sandbox meter (`tools::sandbox`), the tools' access scopes (`tools::access`), the
`Redactor`, `GitAt` with the file listing (`tools::gitcli`, whose git writes and restores stay here) and the paths' confinement
(`tools::files::confine`). These paths re-export the library, so nothing that names them changes. The first tools on the
port are `list_files`, `find_files` and `search_files`, then `read_file` and `read_files`, then `write_file` and
`edit_file`, then `apply_patch`: `tools::find` and `tools::files` still declare them (their descriptions are what the model reads, pinned by
`tests/tool_specs.rs`) and `adam_code_tools::find` and `adam_code_tools::files` do them. What follows a write (the check
epoch moved, "Run the checks again before you commit.", the note of a published scratch project) is the coder's
`CodeWorkspace::after_write` in `src/tools/workspace.rs`, pinned by `tests/write_results.rs`. The commands have their port,
`CommandWorkspace`, which `ToolEnv` implements in the same file (the run's environment, `CHECK_TIMEOUT_SECS` and
`CHECK_OUTPUT_TAIL_BYTES`, the kept files): `ToolEnv::run` and what a command shows and keeps (`tools::output`) are
`adam_code_tools::commands` and `adam_code_tools::output`. `run_command` is declared in `tools::inspect` and done by
`adam_code_tools::inspect`, and `run` is declared in `tools::make` and done by `adam_code_tools::make`; their guard is the
coder's `SlotGuard` (`src/tools/workspace.rs`), over the worktree's `Snapshot`, which stays in `tools::inspect`: its
refusals (the worktree cannot be read, `HEAD` off the run's branch), its verdicts after the command (unchanged, files
changed, undone, unreadable), the note on the commands that keep running in the slot (`refusal_note`) and the answer to a
missing tool are `ToolEnv`'s `CommandWorkspace` methods; `ToolEnv::after_run` (the check epoch moved, the note of a
published scratch project) follows each `run` that ran, once, before its guard is settled. `tools::gitcli::status_text`
is `adam_code_tools::git::status_text`, re-exported. Both tools are pinned by `tests/command_results.rs`. `Redactor::from_config` is the
coder's own trait, `RedactorFromConfig`, re-exported at the crate root.

```mermaid
sequenceDiagram
  participant O as Orchestrator (A2A client)
  participant S as adam-coder (A2A server)
  participant R as Runtime + workers
  participant M as Model (OpenAI-compatible)
  participant W as Worktree
  participant G as Git remote + GitHub
  O->>S: SendStreamingMessage "in repo X, do Y"
  S->>R: start run (task id = run id)
  loop until the model stops
    R->>M: next turn
    M-->>R: tool calls
    R->>W: prepare_workspace / read_file, write_file, apply_patch / run_checks
    R-->>O: progress (status updates)
  end
  R->>G: commit_and_push (with pull_request), or open_pull_request
  R-->>O: artifacts (checks, branch, pull_request) then completed
```

## Tools

| Tool | Does |
|---|---|
| `prepare_workspace { repo_url, base_branch?, branch? }` | `RunWorkspace::add_repository` for the run: **a slot of the run's workspace** (a worktree named after the repository: `slot: <dir>` in the result), idempotent per repository, so a restart or a repeated call reuses it and a second repository is added next to the first ([below](#the-workspace-of-a-run)). **Only for a repository that is granted**: one the person named in their own messages of the run, or agreed to add when `request_repository` asked (see [the rules](#the-rules-in-code)); any other is a tool error that sends the model to `request_repository` (or to `ask_user`, when it has no repository to ask about). Without `base_branch` the worktree starts from the repository's default branch (`Workspaces::default_branch`, what the remote's `HEAD` names; a repeated call in a prepared workspace reuses its base without asking the remote). A `base_branch` the remote does not have is a tool error that lists the remote's branches (the first 30) so the model can pick one or ask. **A repository with no ref at all (just created) is a normal start, not an error**: the call completes and says the repository is empty and that no worktree was made, with the way on (`start_scratch`, then `publish_scratch`, which gives the repository its first commit); it is told the same with or without a `base_branch`, and nothing is written to the repository. With `branch` (a branch an earlier `commit_and_push` of the conversation reported for this repository), `Workspaces::prepare_continuing`: the worktree starts from that branch, and `open_pull_request` later adds the run's commits to it and so updates its pull request (see [A task that continues a task](#a-task-that-continues-a-task)) |
| `start_scratch { name? }` | `RunWorkspace::add_scratch_for` for the run and its conversation (and then `Environment::seal`, like `prepare_workspace` and `publish_scratch`: a run pod mounts each slot on its own, [below](#a-pod-of-its-own-for-each-run)) (`scratch` unless named; `^[a-z0-9][a-z0-9._-]{0,63}$`, not ending `.git`): **a scratch slot**, a local git repository with an empty root commit, to build and test something in before any repository is named. Idempotent per name; a name a repository's slot has, or a bad one, is a result that says so. A project the conversation's earlier tasks made is returned with the files it holds listed. The result says the project **stays for the conversation** (the next tasks find it; it goes after days with no task in it) and that nothing reaches a repository unless it is published, and that the model must tell the person ([below](#scratch-projects)). Every tool that works in a slot works in it: the file tools, `run_command`, `run_checks`, `delegate_to_opencode` |
| `publish_scratch { repo_url, scratch?, base_branch?, path?, overwrite? }` | puts the files of a scratch project into a repository **that is granted** (the same rule and the same refusal as `prepare_workspace`, checked before anything talks to a remote): the repository's slot is found or made, an **empty** remote (no ref at all) first gets an empty-tree `Initial commit` on its base branch (`Workspaces::initialize_empty`: the only push outside `agent/*`, never forced; `main` unless `base_branch`), a repository that **already has files** needs `path` (a directory of it) or `overwrite: true` (the person's to decide: the result tells the model to ask), then `copy_into` (all or nothing, collisions listed). The project remembers where it went (`published_to`). The result says which slot to use next and whether the checks that ran on the project hold for this code ([below](#scratch-projects)) |
| `run_command { command, cwd?, repo?, timeout?, output? }` | **looking around**: `git branch -r`, `ls`, `cat README.md`, `git log`. Run in the run's environment ([below](#where-the-processes-of-a-run-run)) with the same shell, `cwd` rule, timeout and output cap as `run_checks`, but it emits **no** `checks` artifact, uses **no** check cycle, and a non-zero exit is a plain answer, not a failure. It is not an editing path: `HEAD`, the branch, the tree of the worktree (what `commit_and_push` would commit), the refs and the git configuration (see [below](#looking-around-and-what-it-may-not-do)) are recorded before the command, and a command after which any of them differs is **undone** (`git reset --hard`, `clean`, `read-tree`: uncommitted work of the run comes back exactly) and refused, with a message that sends the model to `run` (to make something with a command) or to the file tools (to change code). Writes to ignored paths (build output) are not changes. Its output is shown by default (`output: "full"`; `"on_error"` makes a success [one line](#kept-output-read_output-and-the-timeout-and-output-of-a-command)). **For looking**: see `run` for making and `run_checks` for checking |
| `start_command { command, cwd?, repo?, wait?, wait_for? }`, `stop_command { id }`, `list_commands {}` | **a command that keeps running** (a development server, a watcher), read with `read_output` and gone with its run ([below](#commands-that-keep-running-start_command-stop_command-list_commands)). `start_command` (tier `edits`, a slot the run may write, never a reference) waits `wait` seconds (default 5, 1 to 120), or until a line has `wait_for`, or until it ends, and answers with the id (the call's output id), the first page of the output so far and its last line, `[running: N lines so far; next page: offset=N+1]`; `stop_command` and `list_commands` are tier `plan` |
| `file_diagnostics { path, repo?, wait?, offset?, limit? }`, `find_definition { path, line, symbol, occurrence?, repo?, wait? }`, `find_references { path, line, symbol, occurrence?, include_declaration?, repo?, wait?, offset?, limit? }` | **what a language server says** about a file (Rust, TypeScript and JavaScript, Python, Go, Dart, C and C++, TOML, YAML, JSON, shell, Dockerfile): the errors and warnings, a definition, the references. Read only, tier `plan`, allowed in a reference, offered unless `LANGUAGE_SERVERS=off`; the position is a `line` and the `symbol` on it, never a column ([below](#language-servers-file_diagnostics-find_definition-find_references)) |
| `read_output { id, offset?, limit? }` | a kept output, **one page at a time** ([Kept output](#kept-output-read_output-and-the-timeout-and-output-of-a-command)): the plain lines of what a command printed (or of a long MCP result) behind the id its result named, at most 2,000 lines or 50 KiB, and a last line `[more: N lines left; next page: offset=K]` or `[end: N lines]`; a negative `offset` reads from the end. The same call gives the same bytes. Tier `plan`; read in the coder's own process, never in a run pod. An id that is not one, that nobody kept (or whose run's files were removed) or that belongs to another run is an error result that says which |
| `run { command, cwd?, repo?, timeout?, output? }` | **making something with a command, and keeping it**: `npm run render`, `python chart.py`, an install, a build. Runs exactly as `run_command` does (the run's environment, the same shell, `cwd` rule, `CHECK_TIMEOUT_SECS` and output cap, secrets hidden from the child, a missing tool reported as a missing toolchain), but the **files it changes stay**, and the result lists what `git status` shows (files the project ignores are kept too and are not listed). It is **never a check**: no `checks` artifact, no cycle, nothing written to the run's notes, so the gate cannot see it; the files it changed make an earlier green check stale, which the result says. It cannot touch git: the same record as `run_command`'s is compared after the command, minus the files, and a command that changed `HEAD`, the branch, a ref, the `.git` file, the configuration or `info/exclude` is **undone entirely, its files included**, and refused ([below](#making-something-with-a-command)). A timeout kills the process group and what it had written stays. A command that succeeds is [one line](#kept-output-read_output-and-the-timeout-and-output-of-a-command) by default (`output: "on_error"`; `"full"` shows it), its output kept for `read_output`. Progress lines: `running: <command>`, then `changed files: <command>` or `ran: <command>` |
| `request_repository { repo_url, reason, reference? }` | **asks the person** whether another repository may join the workspace: the run parks (`input-required`) on a question **the tool writes**, which names the repository and quotes the model's `reason` (one line, at most 300 characters: `May I add the repository acme/lib (https://github.com/acme/lib) to this workspace? The agent says why: "..."`) and offers `Yes, add acme/lib` and `No`, as a form (one `Choices` question, id `consent`) on a screen that can draw it and as text on one that cannot (the same machinery as `ask_user`'s `choices`, [below](#asking-with-choices)). Only a yes adds the repository (it is then **granted**: the model calls `prepare_workspace` with it); the model never grants, see [the rules](#another-repository-only-with-the-persons-yes). A repository already granted is a result that says so (nobody is asked); one the person turned down (an explicit `no`) is an error result that says not to ask again; a message that is neither a yes nor a no (`wait`, `?`) records nothing, and the tool asks again; one the workspace's policy would refuse (its host is not in `ALLOWED_REPO_HOSTS`, or it is a local path) is an error result **before** anyone is asked. In a run another agent started it asks nobody and says so in an error result ([below](#when-another-agent-asks-nobody-to-agree)). `asks_user()` is `true`, so it runs alone; a subagent may have it, and the loop refuses its question in a child run nobody can answer | With `reference` (the name of one a prepared repository listed in its `.agents/references.json`) it asks to **read** that repository and never change it: [References](#references).
| `create_repository { owner, name, private?, description? }` | creates a new, **empty** repository (no commit: `publish_scratch` gives it its first), and only **after the person agrees, every time, unless they picked the `bypass` tier for the message**. The owners are `CREATE_REPO_OWNERS` when it lists some (a list restricts to exactly these), else, for a **GitHub App** that names its accounts, those (`GITHUB_APP_OWNERS` as a list, or the pinned installation's account; **`GITHUB_APP_OWNERS=*` does not count**, list the owners in `CREATE_REPO_OWNERS`), else none (a token with no list creates nothing); any other owner is an error result that says so; **when nobody may create, the tool is not in `coder_tools` at all**, so the model is not offered it, and the tool's own refusal stays as the last line of defence for a caller that composes its own tool set; it needs the `auto` tier; private unless `private: false`; `name` is `^[A-Za-z0-9._-]{1,100}$`, not `.`/`..`, not ending `.git`; `description` is at most 350 characters. The first call parks the run on a question **the tool writes** (`May I create the repository acme/fib on github.com? It will be private and empty.`, with the description quoted, and the options `Create acme/fib` and `Don't create it`); the answer comes back as that call's result, and **the model calls the tool again** with the same arguments: with a recorded yes for exactly `owner/name` **and that visibility** it creates the repository (a yes to the private one does not cover a public one), waits up to 10 s for it to be reachable over git, and grants it (the key of its clone URL) and records it (`RunNotes::created_repos`); a repeat after that is the same result and creates nothing; after a no it is an error result that says not to ask again; in a run another agent started nobody is asked ([below](#when-another-agent-asks-nobody-to-agree)). See [below](#a-repository-of-its-own-on-request). `asks_user()` is `true` |
| `read_file { path, offset?, limit?, repo? }` | a text file of the worktree, **confined to it** ([below](#reading-and-changing-files-itself)), **one page at a time** ([below](#paged-reads-read_file-list_files-find_files-search_files)): at most 2,000 lines or 50 KiB, each line behind its number, and a last line that says what is left (`[more: 3000 lines left; next page: offset=2001]`) or that it is the end (`[end: 5000 lines]`); a negative `offset` reads from the end; a line over 2,000 characters is cut and says how long it was; a missing file names the closest paths git knows; `start_line` and `end_line` are kept as the old names of `offset` and `limit` (`offset` with `start_line` is refused); a binary file (a NUL byte) is "binary file, N bytes, not shown". Progress line: `read <path> (<slot>)` | `repo` may name a reference ([below](#references)).
| `read_files { paths, repo? }` | 1 to 16 text files of the worktree in **one call**, in the order given ([below](#paged-reads-read_file-list_files-find_files-search_files)): each behind a line that names it, then its numbered lines, its first page at most 400 lines or 8 KiB; a cut page ends with `[more: N lines left; next page: read_file path=<path> offset=K]`, and the whole result is at most 32 KiB, so a file it had no room for is `[not shown: read it alone with read_file path=<path>]`. A file that is missing, is binary (a NUL) or is not UTF-8 is one line that says why, and the other files are still shown; a path that leaves the worktree is refused the same way. A directory's project instructions are shown once, before the first of its files. Progress line: `read <n> files (<slot>)` | `repo` may name a reference ([below](#references)). |
| `list_files { path?, offset?, limit?, repo? }` | one directory of the worktree, not recursive, sorted by the bytes of the name; a directory ends in `/`, a link in `@`; hidden entries show, `.git` does not. Page of 200 entries. Tier `plan` | `repo` may name a reference ([below](#references)).
| `find_files { pattern, path?, offset?, limit?, repo? }` | the files below `path` whose path matches a glob (`*` stays within a directory, `**` crosses, `{a,b}`; a pattern with no `/` matches names anywhere), files git ignores left out, sorted. Page of 100 paths. Tier `plan` | `repo` may name a reference ([below](#references)).
| `search_files { pattern, path?, include?, literal?, offset?, limit?, repo? }` | the lines of the files below `path` that match a regular expression (`literal: true`: plain text), as `path:line:text`, sorted by path and line; `include` is a glob over the paths. Page of 100 lines. Tier `plan` |
| `write_file { path, content, repo? }` | creates or replaces a file with exactly `content` (at most 1 MiB), creating its parents; written next to its target and renamed over it, so an interrupted write never leaves half a file, and the mode of a replaced file is kept. Refuses a path through a symlink and anything inside `.git`. Progress line: `wrote <path> (<slot>)` | Refused in a reference.
| `apply_patch { patch, repo? }` | a unified diff (at most 1 MiB) with `a/` and `b/` before the paths, for one or several files, checked before it is applied and then applied by `git apply`, all or nothing; its result lists the files changed. Progress line: `patched <files> (<slot>)` | Refused in a reference.
| `edit_file { path, old, new, replace_all?, repo? }` | replaces **exact text** in a file of the worktree, confined like `write_file` ([below](#reading-and-changing-files-itself)): `old` (blanks and line breaks included) must be in the file, once unless `replace_all`. **The exact match is tried first; when it fails, line endings and trailing spaces or tabs on a line are tolerated (leading whitespace is not), and the edit replaces the original bytes at the matched span, so the rest of the file keeps its own endings and blanks.** A file that is not there, a directory, binary or non-UTF-8 content, one over 1 MiB, an empty `old`, and `old == new` are results that say so. **When `old` is not found it changes nothing and shows the closest region**: its line numbers, two lines of context around it, the first line where it and `old` differ, and a hint when only blanks differ. A tolerant match in several places without `replace_all` is refused as a miss too. **When `old` is in the file several times and `replace_all` is not set** it says how many times and at which lines. Written like `write_file` (a new file renamed over the old, the mode kept). Progress line: `edited <path> (<slot>)` | Refused in a reference.
| `share_file { path, repo?, name? }` | shows the person **a file of the workspace**: the file is read in this process (confined like `read_file`: relative to the slot, no `..`, nothing inside `.git`, a symlink only while it stays inside the worktree), must be a regular file of at most 4 MiB, and comes back as a **file artifact** with its media type and filename; the model's result is one line, `Shared chart.svg (1.2 KiB, image/svg+xml). To show it in your answer, write ![description](chart.svg).` (the second sentence for an image only; a third gives its SHA-256, `To use it as the picture of an \`ask_user\` option, pass image {sha256: "<hash>", alt}.`), never the bytes. It works on what a command made in a run pod too (the workspace is one directory). See [Sharing a file](#sharing-a-file) and [ADR 0012](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0012-files-as-a2a-artifacts.md). Progress line: `sharing <path> (<slot>)` |
| `run_checks { command \| commands, cwd?, repo?, timeout?, output? }` | **the project's real checks only** (what its CI, README or Makefile run). Give one command with `command`, or several **independent** ones with `commands` (a JSON array): they run at the same time, at most `MAX_PARALLEL_TOOL_CALLS` at once (`1` runs them one after another), each through the process pool, and the call passes only when every one of them passed, with the failing ones in the caller's order. `bash -lc <command>` in the worktree (`sh -lc` where the image has no bash; a login shell keeps the toolchain `PATH` from `/etc/profile.d`, and bash-isms such as `${PIPESTATUS[0]}` work), a `cwd` must stay inside it, timeout kills the process group (and tells the run's environment), output tail capped, secrets hidden from the child; artifact `checks` (see [Artifacts](#artifacts)). A command that passes is [one line](#kept-output-read_output-and-the-timeout-and-output-of-a-command) by default (`output: "on_error"`; `"full"` shows its output), its output kept for `read_output` under an id of its own. A command the shell cannot find is a **missing toolchain** (below), not a failed check; a failure the base commit has too is **pre-existing** (below), not a cycle. A **failed** call asked again for the same commands (by the SHA-256 of their raw text, in order), directory, timeout and slot on exactly the same tree, at the same epoch (`run` and the file tools bump it), is **not run again**: the answer quotes its findings, names the call that made them, spends no cycle and emits no artifact. A **passed** call asked again on exactly the same tree, at the same epoch, is not run again either: **a pass is the tree's verdict, reused on the same identity** — the tree id (tracked changes and untracked, not ignored files), the call and the run's file/environment epoch (`run` and the file tools bump it: a check may read a file the project ignores, which the tree id does not show), never on when it ran — and the answer says the checks passed, with the earlier run's `checks` report marked `reused` (the summary says which results were reused). One call spends **one** cycle when any of its commands fails. A call that **ran** the commands reports its verdict (`si.check`: passed, pre-existing) to the self-improvement memory's outcome observer when there is one (ADR 0081 decision 7); a call answered from an earlier run (reused, repeated) reports nothing |
| `use_repository_environment { repo?, config?, off? }` | **a source's tool, not one of `coder_tools`**: ADR 0052's way for a run pod to run the image the repository's own `devcontainer.json` names. Offered only when `RUN_ENVIRONMENT=kubernetes`, `RUN_POD_REPOSITORY_IMAGES` names a prefix and a writable slot has a configuration; withheld with the reason otherwise, and a call is refused in words. It reads the file, checks the image against the prefixes, records the choice and makes the run's pod **now** (the pull and the start are this call's steps), then answers with the image, the file and the keys it ignored. `customizations.adam.image` wins; a configuration that only builds or uses Compose is refused. `off: true` goes back to the deployment's image. No lifecycle command is run and no `containerEnv`/`remoteEnv` is set by this slice: the result lists them as ignored; the digest the node pulled is not reported and a changed file does not reset the run. The choice is the pod's annotation (and the coder's memory across an idle sweep), so a restarted coder keeps it while the pod exists; it is not in the run's metadata. Tier `plan`, exclusive |
| `commit_and_push { message, pull_request?, repo? }` | in a **scratch project**: a commit, locally, and nothing else (no push, no `branch`, no bound `checks`; it says nothing is published until the person names a repository), and a `pull_request` in the call is refused as `open_pull_request` refuses one. In a repository: `commit_all` + `push` to **the run's own branch** `agent/<run>` (also for a run that continues a branch, which this tool never touches); artifacts `checks` (bound to the pushed commit, see [Artifacts](#artifacts)) then `branch`. With `pull_request` (`title`, `body`, `accept_red_checks?`) it then opens (or updates) the pull request **in the same call**, through exactly the gate and the path of `open_pull_request` ([below](#the-rules-in-code)): artifact `pull_request` after `branch`, and a refusal leaves the commit and the push standing. It records the line of work in the run notes itself (`RunNotes::pushed_branches`), and its text ends with `repository: <url>` and `branch: <name>` lines (the last two lines: the fallback by which a later task learns which branches exist when the notes are not at hand) |
| `open_pull_request { title, body, accept_red_checks?, repo? }` | a scratch project has no remote: it is a result that sends the model to `publish_scratch`. In a repository, after the gate (below), moves the branch the run continues to the pushed commit (`Worktree::publish`: `git push origin <own>:<continued>`, never forced), then reports the pull request already open for the branch ("was already open", title and description unchanged) or opens one with `CodeHost::open_pull_request`; on an already open pull request with accepted red checks it adds a comment with the note; artifact `pull_request`: a data part (`url`, `number` as a string, `branch`, `repository`, `commit`: the head the gate let in, `verified`: whether the checks passed on exactly its code) followed by an A2A `url` part with the pull request's URL (`Part.url`, so a chat UI shows a link). The `pull_request` of `commit_and_push` is this path, called with the slot it already resolved: one gate, one implementation |
| `merge_pull_request { repo, number, method?, delete_branch? }` | merges a pull request, with `squash` (the default), `merge` or `rebase`: one **this conversation pushed** whose checks passed, at once; **any other**, or a red-checks override, only on the person's yes to a **form this tool draws itself** ("Merge owner/name#N into base?", "Merge it" or "Not now"; at `bypass` nothing is asked; in a run another agent started nobody is, and the tool refuses, [below](#when-another-agent-asks-nobody-to-agree)). The tool is `asks_user`, so a subagent's question is refused unless it is a round of a kept-open session a client shows. The code host reads the pull request first and merges the head it read (`sha`), so a head that moved is refused; a pull request merged already is reported as it is; `delete_branch: true` deletes the head branch only when it is a branch of that very repository and not the base, and a branch GitHub will not delete is a note, never an error. **GitHub's own rules decide at every tier** (branch protection, required checks and reviews, conflicts, the App's permissions): a refusal is the tool's error result **in GitHub's words** with the class of the error (`rejected` for a merge the rules refuse, `unauthenticated` for a permission), and the model tells the person. Needs the `auto` tier ([below](#access-tiers-what-the-person-lets-it-do-alone)). `src/tools/admin.rs` |
| `rename_repository { repo, new_name }`, `delete_repository { repo, confirm }` | rename a repository, or delete it for good, **only a repository the person named** (their words, a yes to `request_repository`, or a repository this run created: a bare name is never enough for an act that cannot be taken back). `confirm` must be exactly the repository's `owner/name` (without regard to case), checked before the host is asked, so that a slip of the model deletes nothing. A rename grants the new address; both are noted in the run's notes once the host answered, so a repeat is the same answer. Same refusals as the merge. Need the `bypass` tier. `src/tools/admin.rs` |
| `ask_user { question, title?, description?, choices?, freeInput?, submitLabel? }` | `ToolError::NeedsInput`: the run parks, A2A reports `input-required` with the question. With `choices` (up to 8 questions as one form: a title, why the coder asks, radio buttons, checkboxes, a searchable list, a deck of pictures or a typed answer, each option with a label and a description) and a screen that can draw it, the question carries an A2UI surface and the person's answers come back as the result; see [Asking with choices](#asking-with-choices). The instructions say the coder MUST ask with `choices` whenever it offers options, never as a list in prose. It is [`adam-ui`](../../crates/adam-ui/README.md)'s tool under the coder's own words about when to ask, and `asks_user()` is `true`; a subagent may have it, and only a round of a kept-open session the person sees may ask them |
| `show { blocks, title? }`, `ui_catalog {}` | the screen's components as tools ([`adam-ui`](../../crates/adam-ui/README.md)): `ui_catalog` lists what the person's screen can draw, `show` draws blocks of it beside the text answer. A coding task does not need them; they answer "answer in text" when the screen sent no catalog |
| `plan_work { title?, items }`, `plan_check { id, status, note? }`, `plan_add { items, after? }` | the plan ([`adam-ui`](../../crates/adam-ui/README.md#the-plan), ADR 0044): a checklist of at most 50 items the person sees and the model keeps, in the conversation's state (journaled, kept by a task that continues another). Each call returns the whole plan as short lines and draws it on a screen that can (a `Checklist`, else lines of text, else only the step). **Tier `plan`**: they change nothing outside the conversation, so they are shown and allowed at every tier. The coder's redaction layer scrubs the plan's texts as it scrubs a result. A subagent has none (the shipped ones list only `read_file` and `run_command`) |

A folder's `mcp.json` adds the tools of its MCP servers to these, named `<server>__<tool>` (see [MCP tools from the
folder](#mcp-tools-from-the-folder)); they are not part of the twenty-six. The shipped folder's own `mcp.json` adds
eleven **read-only** tools of GitHub, `github__get_file_contents`, `github__list_branches` and the
rest (see [GitHub over MCP](#github-over-mcp-read-only)). The tools the conversation's endpoint lists
(`thread-tools/v1`) are offered too, at every model turn, under their listed names: a `ToolSource`, not a tool of
this crate (see [Asking with choices](#asking-with-choices)). A call to one waits as long as the tool says it may take (`_meta["thread-tools/v1"].timeoutSecs`), at most `THREAD_TOOLS_MAX_CALL_SECS`; a tool the orchestrator reports as a step gets no step of the coder's; and a message that mentions agents adds a "Mentioned agents" block to the instructions ([`adam-ui`](../../crates/adam-ui/README.md), [ADR 0015](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0015-tools-the-orchestrator-reports-long-calls-and-mentioned-agents.md)).

Twenty tools are written in this crate; the other six are `adam-ui`'s (the screen's three and the plan's three), built from `ToolEnv::ui`. Each of the twenty is an `async fn` under `#[tool]` (`adam::tool`, see the [`adam` README](../../crates/adam/README.md#tool)) in
`src/tools/`: the function's doc comment is the description the model reads, the parameter docs are the
argument descriptions, and `State<ToolEnv>` is the shared environment. `coder_tools(&env)` is
`tools![..]` wrapped so that every call is checked against the access tier of the run (`Gated`, [below](#access-tiers-what-the-person-lets-it-do-alone)) and everything a tool returns or fails with passes through the `Redactor` (**without `create_repository` when
nobody may create repositories** (no `CREATE_REPO_OWNERS`, and credentials that are not a GitHub App): the model is not offered a tool that would only refuse, so it cannot offer "a new repository" in a
question or call it with an owner of its own making; the prompt says so, see [Where the prompt and the card live](#where-the-prompt-and-the-card-live)), and
`CoderAgent` gives the agent the `ToolEnv` as state (`LlmAgentBuilder::state`), which is where the tools read it.
The specs the model sees are pinned by `tests/fixtures/tool-specs/*.json` (see [Tests](#tests)); tool names and the
journal's `tool:<call id>` step names are unchanged, so a run started before the port replays.

### Steps: what the person sees of the work

The card lists `steps/v1` ([ADR 0007](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0007-progress-as-steps-and-streamed-text.md); the contract is
the orchestration layer's `docs/api/steps-v1.md`), and every tool call is a step to a client that activates it. Most are
plain steps **labelled with a title a person reads**, not the tool's name (`#[tool(label = "...")]`; the model still calls the tool
by its name; [ADR 0027](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0027-every-tool-has-a-title-for-its-step.md)), whose progress lines
(`running checks: ...`) are updates of their own step:

| Tool | Title | Tool | Title |
|---|---|---|---|
| `prepare_workspace` | Prepare the workspace | `run_command` | Run a command |
| `request_repository` | Ask to use a repository | `run` | Make files with a command |
| `create_repository` | Create a repository | `read_file` | Read a file |
| `read_files` | Read files | | |
| `start_scratch` | Start a scratch project | `write_file` | Write a file |
| `publish_scratch` | Publish a scratch project | `apply_patch` | Apply a patch |
| `edit_file` | Edit a file | `share_file` | Share a file |
| `commit_and_push` | Commit and push | `open_pull_request` | Open a pull request |
| `ask_user` | Ask you | `show`, `ui_catalog` | Show on your screen, List what the screen can draw |
| `plan_work` | Write the plan | `plan_check`, `plan_add` | Update the plan, Add to the plan |
| `turn_output` (the endpoint's) | Send the answer | `subagent_start` and the four others | their own titles (`adam-llm-agent`) |

`tests/agent_files.rs` (`every_tool_of_the_coder_has_a_title_for_its_step`) fails for a tool with none, so a new tool must
bring its title.

**Each step also has a picture**, the `icon` of `steps/v1` (`#[tool(icon = "...")]`), by what the call does:

| Icon | Tools |
|---|---|
| `read` | `read_file` |
| `search` | `list_files`, `find_files`, `search_files` |
| `edit` | `write_file`, `edit_file`, `apply_patch` |
| `execute` | `run_command`, `run`, `run_checks` |
| `git` | `prepare_workspace`, `commit_and_push`, `open_pull_request`, `merge_pull_request`, `rename_repository`, `create_repository`, `publish_scratch` |
| `delete` | `delete_repository` |
| `file` | `start_scratch`, `share_file` |
| `think` | `ask_user`, `request_repository` (the tools that ask the person), `plan_work`, `plan_check`, `plan_add` (the plan) |

`show` and `ui_catalog` have none, and neither has a call to a GitHub MCP tool (an MCP tool says a title, not a picture).
The calls of the orchestrator's own tools (web search, reading a page) are steps the orchestrator reports itself
(`reportsStep`), so their picture is its to choose. `every_tool_of_the_coder_has_an_icon_for_its_step` pins the table.
The `opencode` icon stays in the vocabulary (`StepIcon::OpenCode`, adam-ui's icon list) because `steps/v1` and the catalog are shared; the coder no longer sends it ([ADR 0038](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0038-the-coder-drops-opencode-and-adam-acp-stays-a-library.md)). Every tool call is one step, as for every other tool.

**A tool call's step also carries what the tool was given and what it answered** ([ADR 0011](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0011-a-tool-calls-step-carries-its-input-and-output.md)):
the arguments of `write_file`, `run_checks`, `prepare_workspace` and the rest as `input` on the report that starts the step
(strings cut at 512 characters, 4 KiB in all), and the tool's result, or the error it ended with, as `output` on the report
that ends it (8 KiB, head and tail). The coder's `Redactor` goes over every string of both **before** the cut
(`Redactor::step_io()`, given to the assembly in `CoderAgent::try_from_def`), so a token the model was told or found, and an
installation token as soon as it is minted, never reaches the steps; `tests/e2e.rs`
(`a_steps_input_and_output_carry_the_call_and_never_a_secret_the_process_holds`) pins it. The orchestration layer redacts patterns
on top and has a switch to drop both. A client that did not activate steps reads the same work as lines of text: the title of
a tool call when it starts, `<title>: done` or `<title>: failed: <output>` when it ends (`tests/e2e.rs`, `tests/tools.rs`).

### Streamed answers: the words as the model writes them

The coder **streams its model calls** (`LlmAgentBuilder::stream_text`, on by default), and its card lists `text-stream/v1`
([ADR 0007](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0007-progress-as-steps-and-streamed-text.md); the contract is the orchestration layer's
`docs/api/text-stream-v1.md`). A client that activates it reads each answer as chunks while the model writes (artifact updates
named `reply`, each with where it begins in UTF-8 bytes, the last marked `lastChunk`), then the status that ends the turn (`completed`, or `input-required` for a reply that asks something, which the coder
turns into a question: `PendingQuestion::stream` says which stream the question is), whose message is the whole text
and names the stream (`metadata["https://agents.vymalo.com/a2a/extensions/text-stream/v1"] =
{"streamId": ..}`); the words the model writes before a tool call are stated by a `working` status of their own, the same
way. A client that does not activate it reads the whole reply with the turn, as before, and a blocking `message/send` is
unchanged. The chunks are live and not stored, like every event: what the run records is the final text. The scripted
models of `dev/wiremock/mock-openai` answer a stream as they answer a completion, and `dev/coder-e2e.sh` and
`dev/greeting-e2e.sh` check that the answer arrives as chunks that add up to it.

### Tokens: what each model call cost

The card lists `usage/v1` ([ADR 0032](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0032-usage-per-model-call.md); the contract is the orchestration
layer's `docs/api/usage-v1.md`). A client that activates it reads, after each model call of the coder **and of its subagents**
(`explorer`, `reviewer`, any `subagents/*.md`, whose reports carry the `stepId` of the call that started them), a `working`
status with no message and the call's tokens in the event's metadata: provider `openai`, the alias as `model`, the input,
output, reasoning and cached tokens the gateway says, and the model's window as `contextWindow` (its profile's, else `DEFAULT_MODEL_CONTEXT_WINDOW`). The task carries its
totals per model when it ends or waits, whoever reads it. The coder's token totals are complete: every model call is one of its own (ADR 0038 closed the gap of the OpenCode calls that were in no total).

**Sandbox time, beside the tokens** ([ADR 0043](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0043-sandbox-time-as-usage.md)). The task's `usage/v1` object also
carries a `sandbox` member, for the compute a run pod holds: the wall time of each command of the run, from the moment the coder
spawns the process to its exit (a timeout or a cancel kill included), weighted by the pod's **requests** in the template
(`cpuMillis`, `memoryBytes`; a resource with a limit and no request counts its limit, as Kubernetes does, and one with neither is left out). One entry per shape, at most 8; commands of a subagent
are added to its parent's, and commands that ran at the same time are summed. Every command of a pod passes `ToolEnv::run` (`run_command`,
`run`, `run_checks`, the re-run of a failing check on the base); each reports to the call's `ToolCtx`, and the loop keeps the sum in the run's state with the
call's result. `ToolEnv::session` reports which environment the run asked for:

| The run's commands ran in | The task says |
|---|---|
| a run pod (`RUN_ENVIRONMENT=kubernetes`) | `{"environment": "kubernetes", "usage": [{"cpuMillis": 250, "memoryBytes": 536870912, "commands": 12, "milliseconds": 81234}]}`; `"usage": []` when the pod was asked for and no command ran |
| the coder's own container | `{"environment": "local"}`: not measured, never zero |
| no environment at all (the run only read files or talked) | no `sandbox` |

The pod's idle wait, its start-up and the janitor's tail are not command time and are not counted. Like the totals, it is on the task
when it ends or waits, for every reader, and a request that did not activate the extension is sent nothing new.

### Asking with choices

**Sending while it works** (`steer/v1`, on the card): when a request activates the extension, a message that names the running task
is delivered to it and read at its next step, and a final answer written while one is unread takes another model turn instead of
ending the run, so a message sent during the last model call is answered; a finished task answers `-32004`, and without the
activation the message is refused as before ([`adam-a2a-runtime`](../../crates/adam-a2a-runtime/README.md#steering-a-running-task),
[ADR 0016](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0016-a-message-sent-to-a-working-task-is-steered-into-it.md)).

The person's screen (the orchestration layer's chat) can draw a form. The coder announces that on its card
(`adam_ui::with_card_extensions`: A2UI v1.0 with `acceptsInlineCatalogs: true`, `ui-catalog/v2`,
`thread-tools/v1`, `mentions/v1`, `steer/v1`; `agent_card_from` adds them, with `steps/v1`, `text-stream/v1`, `usage/v1`, `access-tier/v1` ([above](#access-tiers-what-the-person-lets-it-do-alone)), `child-sessions/v1` (added by `adam_service::serve`, not by `agent_card_from`, and only when the backend serves it: [Sessions a person opens](#sessions-a-person-opens)), `commands/v1` (the three commands of `agent/commands/`: `review`, `fix-checks` and `explain`; templates the agent expands, never part of the prompt) and `build/v1` below, and `tests/fixtures/agent/card.json` pins them all; `reasoning/v1` is **not** one of them: the levels are the deployment's `MODEL_ALIASES_FILE` profile of `MODEL`, so `Coder::router` and `serve` add the entry to the card they serve, from `Coder::reasoning_efforts()` ([Reasoning effort](#reasoning-effort))), reads A2A messages as one from
a screen (`vymalo_inbound`, set by `Coder::new_with` and `serve`), and gives the model `ask_user { question, title?, description?, choices?, freeInput?, submitLabel? }`:
three questions at once (a database, a login, where it runs) become **one Choices surface** beside the question, with a title
and a description of why, and the person's answers come back as the tool result, `- db: pg` per question, which the model quotes in its next words.
The screen's catalog says what the form may hold: from catalog version 5 all of it (types, pictures, the free box), on an older one the subset it
has, and in words where nothing can be drawn ([`adam-ui`](../../crates/adam-ui/README.md#the-tools), [ADR 0035](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0035-questions-carry-a-title-a-description-and-typed-options.md)).
The two consent forms (`request_repository`, `create_repository`) set a title and put the reason in the form's description; on a screen that
cannot draw it the description follows the question's first line, so the words are the same. `share_file` tells the model an image's SHA-256,
which is how an option of a form names it as its picture.

```mermaid
sequenceDiagram
  participant S as Screen (orchestrator)
  participant C as Coder (A2A server and worker)
  participant M as Model
  participant E as Thread tools endpoint
  S->>C: message: text, ui-catalog/v2 {version, digest}, the catalog inline or only referenced, thread-tools/v1 {url, token}
  C->>E: tools/list (once per grant, and again after the 60 s TTL, with the grant)
  E-->>C: get_ui_catalog and the tools attached since
  C->>M: the coder's tools, ask_user, show, ui_catalog, plan_work, plan_check, plan_add, then the listed ones except get_ui_catalog
  M->>C: ask_user {question, choices: [db, auth, deploy]}
  C->>C: the catalog: inline, held by digest, or get_ui_catalog once (digest checked)
  C-->>S: input-required: the question and an application/a2ui+json surface (one Choices)
  S->>C: an A2UI action: answers db=pg, auth=keycloak, deploy=compose
  C->>M: the tool result "The person answered through the interface (form ask-<call id>): - db: pg ..."
  M-->>C: "Going with Postgres, Keycloak and Compose."
```

```mermaid
stateDiagram-v2
  [*] --> Asking: the model calls ask_user with choices
  Asking --> Form: the screen's catalog is read and has Choices
  Asking --> TextQuestion: no catalog, none with Choices, or it cannot be read now
  Form --> Waiting: input-required with the surface
  TextQuestion --> Waiting: input-required, the options listed in the text
  Waiting --> Answered: the A2UI action (or the person's words)
  Answered --> [*]: the answers are the tool result
```

What the deployment decides: the URL a message announces for the conversation's tools is an MCP server's, so
**`MCP_ALLOW_INSECURE=true` is needed when the orchestrator is reached over plain `http` on another host** (a compose
stack: `http://orchestrator:8080`); https and loopback need nothing. Without a usable grant (none, expired, refused) the
coder offers no thread tools and asks in text; none of it fails a run. The mock model asks the three questions for a
task that carries `[mock:choices]` (`dev/wiremock/mock-openai/mappings/coder-choices.json`), and
`dev/coder-choices-e2e.sh` runs the chain through the compose stack. How a *live* model uses `choices` is *unverified*.

### Artifacts

A run reports its work as A2A artifacts (`adam_a2a_runtime::artifact_of`): one data part of media type
`application/json`, with an id derived from the content, so a replayed step's artifact carries the same id and a
subscriber sees it once. The exception is a file the coder shares with `share_file`: its artifact is one `raw` part
(see [Sharing a file](#sharing-a-file)).

| Name | From | Data |
|---|---|---|
| `checks` | every `run_checks` call that ran its commands (and one answered from a pass already recorded on its tree, marked `reused`), and `commit_and_push` (bound, below) | `passed`, `commit`, `tree?`, `reused?`, `summary?`, `findings?` (below) |
| `branch` | `commit_and_push`, after its bound `checks` | `repository`, `branch` (the branch the commit was pushed to: the run's own), `base_branch`, `commit`, and `continues` when the run continues another branch that the commit has not been published to yet (it is, by the pull request, after the gate) |
| `pull_request` | `open_pull_request`, or the `pull_request` of `commit_and_push` | `url`, `number` (a string), `branch`, `repository`, `commit` (the pull request's head, 40 hex), `verified` (`true` when the most recent check run on exactly that code passed; `false` when a person accepted red checks or the failure is the base's too), then an A2A `url` part |
| the file's own name (or the `name` the model gave) | `share_file` | no data: one `raw` part, the bytes, with `mediaType` and `filename` ([below](#sharing-a-file)) |

**`checks`** is what an orchestrator gates on. Its data part:

| Field | Type | |
|---|---|---|
| `passed` | bool | every command exited 0 in time **and** `commit` was determined |
| `commit` | string | the 40-hex SHA of a commit: for `run_checks`, the `HEAD` of the run's worktree when the commands ran (`""` only when it could not be read); for `commit_and_push`, the pushed commit |
| `repository` | string, optional | the URL of the repository of the slot the commands ran in; for the verdict `commit_and_push` binds to a pushed commit, the repository it was pushed to. Absent for a check that ran in a scratch project (it has none), and from a report of an older coder |
| `tree` | string, optional | the 40-hex git tree id of the code that was checked: the worktree as `commit_and_push` would commit it (`git add -A`: tracked changes and untracked files, minus what `.gitignore` excludes), computed in a temporary copy of the index that is made outside the volume (a `0700` directory of the process's temporary directory, read from the index as a regular file and not through a link). Absent when it could not be computed |
| `summary` | string, optional | one line: `` `cmd` passed ``, or `` `cmd` failed: exit code 2 `` / `timed out after 900s` / `killed by a signal`; for a call of several commands, `N of M checks passed` or `N of M checks failed`. Says so when the worktree had uncommitted changes on top of `commit`, or that the tree was checked before it was committed |
| `preexisting` | bool, optional | `true` when every failing command **also fails on the base commit** (`base_commit`), before the run changed anything: the failure is the repository's. `passed` is still `false`; a gate that accepts such a failure reads this. Absent otherwise, and from a report of an older coder |
| `base_commit` | string, optional | with `preexisting`: the 40-hex commit `origin/<base>` was at when the command failed there too |
| `reused` | bool, optional | `true` when the results are an earlier call's run, not a new one: the same call had already passed on exactly this tree and nothing ran again. The summary says which results were reused. Absent otherwise, and from a report of an older coder |
| `findings` | `[{check, message}]`, optional | one entry per failing check, in the order the caller gave the commands: `check` is the command, `message` is how it ended, then the tail of its output |

* **From `run_checks`: one artifact per call that ran**, reflecting that run and bound to `HEAD`, with `tree`.
  The agent runs its checks before `commit_and_push`, so this is usually the commit *below* the one that gets
  pushed, with the change still uncommitted (the summary says so). Calls the tool refuses before running anything
  (a bad `cwd`, no workspace, the exhausted cycle budget) emit none, and so does a call answered from a failure
  already recorded on exactly the same unchanged tree: that earlier run's artifact is the verdict on the tree. A
  call answered from a **pass** already recorded on exactly the same unchanged tree runs nothing and emits that
  earlier run's report, marked `reused` (its summary says which results were reused: the verdict on the tree,
  with no check run).
* **From `commit_and_push`: the verdict on the pushed commit,** emitted before `branch`, so a consumer that has
  seen `branch` already has it. The tool compares the tree of the pushed commit with the `tree` of the run's last
  `run_checks`:
  * **Same tree:** the same report bound to the pushed commit: `commit` is the pushed SHA, `tree` its tree,
    `passed` and `findings` are the last run's, and the summary notes it was checked on the identical tree
    before it was committed. This is also what a `commit_and_push` with nothing new to commit reports, when the
    checks ran on the tree that is already pushed.
  * **Different tree, or no `run_checks` in the run:** `passed: false`, `commit` the pushed SHA, `tree` its tree,
    and one finding `{check: "checks", message: "the pushed tree was not checked: the last checks ran on <tree10>
    (or: no check ran in this run), the commit has <tree10>"}`. Edits made after the checks are unverified.
* **The last one for a commit wins.** A run reports several `checks` (red, fix, green, then the bound one). A
  consumer that gates on "the checks for the pushed SHA" takes the last `checks` whose `commit` is that SHA; a
  green one there means the code in that commit was checked. Each is a separate artifact (its id is derived from
  its content); two with identical content share an id and arrive once.
* **No commit is a failure, not a gap.** If `HEAD` cannot be read (no repository, no commit) `run_checks` still
  emits the artifact with `passed: false`, `commit: ""` and a finding named `commit` that says so.
* **Caps.** At most 20 findings and 16 KiB in total (the names and the messages). A message that does not fit keeps its
  end behind a `[cut: the last N of M bytes]` line; findings that do not fit are replaced by a last one named `findings`
  (`[cut: N more findings left out ...]`). A check name is cut at 256 bytes. A run of one command yields one
  finding; a call of several commands yields one per failing command, in the order the caller gave them; the caps
  guard the other cases.
* **Redacted.** The output is scrubbed with the run's `Redactor` (see [Secrets in output](#secrets-in-output)) before it
  is cut, and the finished artifact is scrubbed again on its way out, like every tool result.
* **Replay-safe.** Both artifacts are part of their tool's journaled result and hold nothing that varies between
  executions (no timestamps, no ids of their own), so a replayed step re-emits identical artifacts. The last
  report and its tree, and the 32 before it, are kept in the run's notes (the file next to the workspace that also holds the cycle count),
  written before the tool's result is journaled; the bound report is a pure function of the notes, the pushed SHA
  and its tree. A `commit_and_push` that ran twice (a crash before its result was journaled) commits nothing the
  second time, sees the same `HEAD` and tree, and emits the same `checks` once.

Arguments the schema does not allow (a number where a string belongs, a string where the list of
`commands` belongs) come back to the model as a tool result, `invalid arguments for `run_checks`: ...`. A
blank `command`, an empty list, or neither or both of `command` and `commands`, is the tool's own error, with
words that name both.

### The rules, in code

The system prompt (`agent/instructions.md`, with `{{max_check_cycles}}`; see
[Where the prompt and the card live](#where-the-prompt-and-the-card-live)) tells the model the rules. The tools
make them hold:

* **Pre-existing failures.** In a repository's worktree (not a scratch project), the first time a command fails with an
  exit code, it is run once on `origin/<base>`: a detached checkout beside the slot (`Worktree::add_base_checkout`, the
  slot's installed `node_modules` and `target` linked in) in the run's own environment session, removed afterwards.
  If it fails there too the failure is **pre-existing** ([ADR 0026](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0026-a-failure-the-base-has-too-is-not-the-runs.md)):
  it costs no cycle, the answer says so with the base's output and tells the model the change must not make it
  worse, `CheckRecord::preexisting` and `base_commit` and the `checks` artifact's `preexisting` and `base_commit` say so,
  and `open_pull_request` lets the code through when the last check on its tree is such a failure, with a note in the
  body (and no `accept_red_checks`). The result is kept in the run notes per command, directory and base commit
  (`ChecksNotes::base`, 16 at most), so the base runs once; a command that passes on the base is the change's failure every
  time, and says so. A timeout, a missing tool, a signal or an environment that cannot run it is not conclusive: the
  failure is the change's, as before. It does not prove the change adds no error: the model is shown both outputs.
* **Cycle limit.** Every failed `run_checks` that is the change's costs a cycle, counted per tool call
  id (a replay never counts twice), and a call of several commands counts **once** however many of them failed. A
  failed call asked again on exactly the tree it failed on, with the same commands in the same order and
  nothing a check reads changed since, is answered from the notes and costs nothing (see
  [Artifacts](#artifacts)). At `MAX_CHECK_CYCLES` the tool tells the
  model to stop and refuses to run anything; `commit_and_push` and
  `open_pull_request` refuse too. The run then ends `failed` with the findings
  (the output of the last failing check) and no pull request. **Scratch work and repositories have a budget each,
  counted apart** ([ADR 0013](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0013-run-keeps-changes-edit-file-and-scratch-completion.md)):
  `MAX_CHECK_CYCLES` (3) for a run in a repository's worktree and `SCRATCH_CHECK_CYCLES` (5) for one in a scratch
  project, which is built from nothing and spends tries on its own assumptions. The budget a call spends, and the one it is
  refused by, is that of its slot (`CheckRecord::scratch`, `ChecksNotes::scratch_failures`); each is judged by the last run
  of its own kind; the end of a run uses whichever is spent. `run` and `run_command` never spend one.
* **No PR on red checks.** `open_pull_request` — and the `pull_request` of `commit_and_push`, which
  runs the same gate in the same call — opens a pull request only if the
  most recent check run **on exactly the code the pull request contains** (the
  tree of the pushed `HEAD`, compared with the tree the check ran on, in whichever slot it ran) passed, and the
  branch is pushed. The single override is `accept_red_checks: true` (in either tool), which the
  prompt reserves for explicit user consent obtained with `ask_user`; a pull
  request opened that way says so in its body, and one that was already open says
  so in a comment (its body is not ours to rewrite). It never overrides an exhausted
  cycle budget (a deliberate hardening: after the limit the run must stop).
* **A continued branch is reached only through the gate.** A run that continues a branch
  (`prepare_workspace`'s `branch`) pushes its commits to the run's own `agent/<run>`, never to
  that branch: `commit_and_push` cannot move it. Only the pull request — the `pull_request` of
  `commit_and_push`, or `open_pull_request` — after the check
  above has passed (or been accepted), moves it to the pushed commit, as a fast-forward
  that is never forced. So a pull request that is open for the branch never carries commits that
  nobody verified, and a rework whose checks stay red leaves the branch and its pull request
  exactly as the last verified task left them. The pull request of a continued branch is found by its head
  alone (`find_pull_request_on_head`), and the base branch is recorded with the branch (`PushedBranch::base`,
  inherited with the notes), so a continuing run works against the same base and never opens a second pull
  request. A comment that cannot be posted (accepted red checks on an open pull request) does not undo the
  update: the tool reports the pull request with a warning, records it (`RunNotes::published`, so the verdict
  of a run that ends anyway does not say the pull request was not updated), and posts the note once per
  pushed commit. If the branch moved on the remote since the task
  started (someone pushed to it), it is not overwritten: the tool says so, names the run's own
  branch where the commits are, and tells the model to ask the person.
* **Completion policy.** When the model stops (a turn without tool calls) the
  run completes only if it opened a pull request (or updated the one of the branch it
  continues). A run that ends with red
  checks, the check-cycle budget used up and no pull request fails instead of
  completing, whatever the model says. So does a run that ends without a pull
  request because GitHub or git rejected the credentials (the model cannot fix a
  bad token, or an App that is not installed there): the error names `GITHUB_TOKEN`, or the `GITHUB_APP_*`
  variables in App mode. **A reply that asks something is a question,
  not a completion**: the model
  that answers "Hi! Which repository should I work on?" in plain text asked
  something, and the run parks exactly as if it had called `ask_user`: A2A
  reports `input-required` with the model's text (trimmed; a fixed sentence when
  there is none) as the question, the run waits with no timer, and the next
  delivered message resumes it. What asks is read from the words (`asks_the_person`
  in `src/agent.rs`): a sentence that ends in a question mark (`?`, `？`, `؟`, with
  closing quotes or emphasis after it) in the **last paragraph**, outside code spans,
  code blocks and links. A rhetorical question earlier in a long answer does not make
  the reply a question, and a request that is no question ("Tell me the repository")
  is not read as one: the instructions tell the model to ask, or to use `ask_user`.
  A reply with no words and one cut by the model's length limit (`output.truncated`) wait
  too, as does **any reply while repository work is left undelivered** (`owes_delivery`):
  a worktree with changes nobody committed, commits nobody pushed, a push with no
  pull request, or a rework that did not update the pull request it continues (red checks with cycles left included: fixing or asking is the model's
  call). **Every other reply completes the task**: an answer, a report, "Merged - main is
  at 1912174" ask nothing, so the thread shows the work as done, not as blocked
  (it used to wait whatever the reply said, [ADR 0034](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0034-a-turn-that-asks-nothing-completes-and-scratch-lives-for-the-thread.md)),
  and the person's next message starts the next task, which continues the conversation. The conversation is made to say what happened:
  the model's last message gets an `ask_user` call carrying that text, and the
  person's answer is that call's result, as for a real `ask_user`, so the
  history stays valid for every provider; its id is `stop` and the turn as five
  digits, nine alphanumeric characters, which the strictest providers accept. The
  turn and check-cycle limits and CancelTask apply to a parked run as to any other.
  **A run with repository work to deliver never completes on its own**, and there is no
  limit on how often it asks: it is a chat, and the person can answer, say
  something else or stop it. The exits are a pull request, an answer that asks nothing, a failure (the rules
  above, a model or tool error that is not retried) and CancelTask (a chat's Stop).
  **A run that reaches `max_turns` or `max_tool_calls`** gets one closing model call in which it may call no tool
  (`adam-llm-agent`) and ends with that answer (`output.limited`), which is never read as a question: with
  a repository or scratch project in the run and nothing delivered the run fails (whether or not changes are left) with `turn limit reached before the work was
  delivered (max_turns = N): <the answer>` (or the `max_tool_calls` form), redacted; with neither (a question, research) it completes.
  A pull request already delivered is a success whatever the limit (the verdict runs first).
* **A scratch project lives for the thread, and what is published is what was checked.** It stays for the conversation:
  the next task takes it over, and the janitor never removes it (a project has no remote, so everything in it is unpushed
  work: ADR 0065 decision 7; the instructions and the tool's result tell the model to say so; [Scratch projects](#scratch-projects)),
  `commit_and_push` there is a local commit and `open_pull_request` is refused, so nothing leaves the process until
  `publish_scratch` copies the files into a repository the person named. The gate does not change: the checks that ran
  on the project are bound to the pushed commit only when its tree is the same ([below](#scratch-projects)).
* **The file tools stay in the worktree.** `read_file`, `write_file` and `apply_patch` check every path with `confine`
  (no `..`, no absolute path, nothing inside `.git`, no write through a symlink, no read that leaves the worktree) and
  `apply_patch` checks the paths git itself reads from the patch, so a hostile path is a refusal the model is told, never a
  file outside the worktree (see [above](#reading-and-changing-files-itself)). They work **relative to the slot's directory as the
  coder opened it**, never by its name, so a slot (or a directory below it) that a command renames and replaces by a link, even
  while a tool runs, is not followed. `run_command` stays read-only beside them.
* **Looking around is not checking.** `run_command` exists so that exploring a repository does not look like
  verifying it: in the owner's live thread the model explored with `run_checks` (`ls`, `cat README.md
  CLAUDE.md` with exit 1 because `CLAUDE.md` was missing, `mvn package`, `ls /usr/lib/jvm`) and every
  exploration was a check cycle, so three "failures" failed a run that had checked nothing. Now exploration
  has no artifact and no cycle, has its changes to `HEAD`, the branch and the working tree undone, and the prompt says to use `run_checks` only for the
  project's own checks.
* **A missing toolchain is reported, and the coder waits.** When a command **exits 127 and says so as a
  shell does** (`sh: 1: mvn: not found`, `bash: line 1: mvn: command not found`, printed by the shell that ran it
  or by a script the command runs; `missing_tool`; both are required, so a nested `sh: 1: gti: not found` in the
  output of a run that exits 101, a bare 127, a missing file or a test that prints "not found" is not one), both
  tools answer that the workspace has no `mvn`: **no check cycle is used, no `checks` artifact is emitted,
  nothing is recorded for the gate**, and the model is told not to retry variants, not to search the filesystem
  and not to install a system toolchain, but to tell the person which toolchain is missing with `ask_user` and
  wait (the owner's decision: the workspace image carries the toolchains it carries, no Java for now). A tool
  that **the project brings itself** (`jest`, `vitest`, `tsc` with a `package.json` that declares it or is
  one of the well-known node tools, `pytest` with a Python project file; `project_dependency_hint`, which reads
  `package.json` with `safe_fs` (a link, a pipe or a file over 1 MiB is no `package.json`)) is a
  dependency that is not installed yet, and the answer says to install the project's dependencies with its own
  command (`pnpm install`, `npm ci`, `pip install -r requirements.txt`, picked from the lock files) through
  `run` **only** (an install that passes under `run_checks` would be a green check on code
  nobody tested); it also costs no cycle. The second time the same tool is reported missing in a run
  (`RunNotes::missing_tools`, one entry per call id so a replay counts once) the answer is to ask the person,
  whatever the project says.
* **A question is answered, not worked on.** The prompt says that a greeting or a question about the
  repository ("List all branches") gets a direct answer (after `prepare_workspace`, with `run_command`) and ends
  the turn; the run then parks as a question like any stop without a pull request, and the chat goes on.
* **Only a repository that is granted.** `prepare_workspace` and `publish_scratch` refuse a
  repository whose key is not **granted** in the run's notes (`RunNotes::named_repos`; a scratch project is
  published only to a granted one: nothing is copied, pushed or even asked of a remote otherwise). A
  repository is granted in one of three ways. **The person named it** in their own messages of the run: the
  task, and every answer delivered to it (user messages and the results of
  `ask_user`, paired with the question by position in the history, because
  a provider that sends no call ids once got `call_0`, `call_1` again in every turn (the OpenAI client now makes up a random id for such a call); what
  the model or a tool wrote never counts, and neither does text quoted in a
  fence labelled `untrusted`, which is how the orchestrator's message that sends
  a job back quotes findings of checks and reviewers: its `request` fence, the
  person's own words, does count). Or **the person agreed to add it**: the model called
  `request_repository`, the tool asked, and the answer was a yes
  ([below](#another-repository-only-with-the-persons-yes)). Or **the coder created it**, after the person agreed
  ([below](#a-repository-of-its-own-on-request)): `create_repository` grants the repository it made, by the key of its
  clone URL. Before every step
  `CoderAgent` reads those messages (and the inbox, without consuming it:
  `Ctx::peek_inbox`) and records what they grant in the run notes; the tool compares the argument with them and never
  trusts the model alone. Repositories are compared as normalised
  `host/owner/name` ([`tools::named`](src/tools/named.rs)): case-insensitive,
  without scheme, credentials, `.git` or a trailing slash; `https://host/owner/name(.git)`,
  `host/owner/name`, `git@host:owner/name`, `owner/name` (the host is the first
  of `ALLOWED_REPO_HOSTS`, `CoderSettings::default_repo_host`) and, for local
  remotes, the absolute path or `file://` URL all name the same repository, a
  port stays part of the host (`http://git-server:8080/local/sandbox.git`) unless
  it is the scheme's default, and `www.github.com` is `github.com`. The
  refusal is a tool result that says which repositories were named (only what
  the person wrote, and not words that are files such as `src/main.rs`) and tells
  the model to ask the person with `ask_user` which repository to work on, or, when the task needs one more,
  to call `request_repository`; it is not a run failure. The tools
  read what `CoderAgent` records, so `coder_tools` under another agent refuses
  every repository.
  A message that continues a parked run (same `contextId`, no `taskId`, while the
  task is `input-required`) is delivered to that run, so a repository named in the
  original request still counts on it. A message after the task ended starts a new
  task in the context; it knows only its own messages unless it references the earlier task
  (`referenceTaskIds`), see [A task that continues a task](#a-task-that-continues-a-task).

```mermaid
stateDiagram-v2
  [*] --> Stepping
  Stepping --> Stepping: tool calls
  Stepping --> Stopped: the model stops (a turn without tool calls)
  Stopped --> Completed: a pull request was opened
  Stopped --> Failed: red checks with no cycles left, or the credentials were rejected
  Stopped --> Completed: the reply asks nothing and no repository work is left undelivered
  Stopped --> InputRequired: the reply asks, is empty or cut off, or repository work is undelivered
  Stepping --> InputRequired: ask_user
  InputRequired --> Stepping: the person answers
  InputRequired --> Canceled: CancelTask
  Completed --> [*]
  Failed --> [*]
  Canceled --> [*]
```

Per-run bookkeeping (cycles, last check, pushed sha, pull request, repositories granted and the answers that granted them, branches the
conversation pushed) lives in
`<WORKSPACE_ROOT>/coder/<run>.json` next to the worktree, written atomically.

### Reading and changing files itself

`read_file`, `write_file`, `edit_file` and `apply_patch` (declared in `src/tools/files.rs`; their code is `adam_code_tools::files`) read and change files of the worktree in this
process, and the instructions say when to use which: small, well-located changes yourself (`edit_file` for a few lines,
`apply_patch` for several changes at once), a broad multi-file change is many such calls, file by file (ADR 0038: until the workers of ADR 0037 exist). The model chooses every path, so the paths are the point.

**The confinement rule** (`confine(root: &SlotDir, rel, Access) -> Result<Confined, String>`, public):

* an empty path, an absolute path, any `..` component and any component equal to `.git` (compared without regard to case)
  are refused;
* to **read**, the path is resolved inside the worktree and the result must not be inside a `.git`: a symlink that stays inside
  the worktree is read, one that leads out is refused, whether it is absolute or goes up past the root. (An absolute link is refused
  even when it points into the worktree: that is the one change from the rule's first form, which canonicalised the path and followed it);
* to **write**, every component of the path that exists is looked at: **any symlink on the way, the file itself included, is refused**
  (also one that stays inside: a write through a link is a write to a place the model did not name);
* the **root** is the slot's directory *as the coder opened it* (`Slot::root()`, an `adam_workspace::SlotDir`): the directory is the
  run's to rename, and a link in its place (to another run's slot) would be followed by anything that uses the name. The slot is opened
  without following a link where it is checked (a link or a file there is not a slot), and **everything below is relative to that
  descriptor**: a path is resolved over held directories, a file is opened by the path the resolution found with no link allowed in it
  (`openat2` with `RESOLVE_NO_SYMLINKS | RESOLVE_BENEATH`; one component at a time with `O_NOFOLLOW` where the kernel has no `openat2`),
  directories are made with `mkdirat`, and a write is a new file (`O_EXCL`) in the directory's own descriptor renamed over its target. A
  swap of the slot or of a directory below it between the check and the use is not followed: the tool goes on in the directory it
  opened, or fails. `confine` itself only **checks** (it opens nothing the caller can use); `read_file`, `share_file` and `edit_file` look
  at the path again as they open it. **Public API changed** (vymalo/another-adam-rs#125): `confine` took the slot's path and returned a
  `PathBuf`; it takes the slot's `&SlotDir` and returns `Confined` (`rel()`, the path below the root), and `GitAt` holds the slot's directory.

Every refusal is a tool **result** that names its reason, not a failed run. `apply_patch` does not trust its own reading
of the patch: it asks `git apply --numstat -z` which paths git would touch (a rename names both ends, however the patch
spells it), checks each with the rule for writing, refuses a mode of a symlink or a submodule (`120000`, `160000`) and a
binary patch, then runs `git apply --check` and `git apply` (hooks and the file system monitor off, no user or system
configuration, never `--unsafe-paths`). **A hunk that does not match changes nothing** and git's message goes to the
model. The line counts of a hunk header are written by a model, which counts badly, so a patch git cannot read or apply as
written gets a second reading with `--recount` (not the first: `--recount` takes the `--- ` line of the next file for a
removed line when no `diff --git` line separates them); the policy refusals are the same under both. `edit_file` is the exact-replace counterpart, added because a model's first `apply_patch` often fails on counts and
context (the owner's chat of 2026-10-02 had two). It takes the path through the rule for writing, reads the file (UTF-8 text
without NUL, at most 1 MiB), counts the places `old` is in, and writes through `write_file`'s own function. The exact match
is tried first; when it fails, the file and `old` are compared again with `\r\n` and `\r` read as `\n` and the spaces and
tabs at the end of each line ignored, and a match is applied to the original bytes at its span (leading whitespace is never
ignored, and an `old` of blanks only is a miss because it would match everywhere). A miss does not guess: it shows the
**closest region** by letting every line of `old` that is in the file (ignoring blanks at its ends) vote for the window it
would sit in, and when no line matches by taking the most alike pair of one of the longest lines of `old` and a line of the
file (Sorensen-Dice over character pairs, at least 0.5); two or more exact places without `replace_all` are refused with
their line numbers, and a tolerant match in several places is refused as a miss. The tools change files and never touch
git: `commit_and_push` commits what the files say, a change made by these tools changes the worktree's tree like any
change, so the commit that follows is bound to a check only after a new `run_checks` (the gate is unchanged).

```mermaid
sequenceDiagram
  participant M as Model
  participant T as apply_patch
  participant G as git apply
  participant W as Worktree
  M->>T: patch (unified diff)
  T->>G: --numstat -z (which paths, never trusting the patch's own spelling)
  G-->>T: the paths
  T->>T: confine each path for writing, refuse symlink and submodule modes
  T->>G: --check
  alt it applies
    T->>G: apply
    G->>W: the files change
    T-->>M: the files changed
  else a hunk does not match
    T-->>M: nothing changed, git's message
  end
```

```mermaid
stateDiagram-v2
  [*] --> Read: the patch, at most 1 MiB, no NUL
  Read --> Refused: a path leaves the worktree, touches .git or a symlink, a symlink or submodule mode, a binary part
  Read --> Checked: git can read it and every path is confined
  Read --> Recounted: git cannot read it or it does not apply as written
  Recounted --> Checked: it does with --recount
  Recounted --> Refused: it does not
  Checked --> Applied: git apply
  Applied --> [*]
  Refused --> [*]: the reason, nothing changed
```

Limits: 256 KiB of a file read, 1 MiB of content or patch. The checks and the write are not one atomic step; the tools of
a run are called one at a time and what a command leaves running is killed with it, and a write goes to a new file that is
renamed over its target, which replaces a symlink that appeared meanwhile instead of following it.

### Kept output: `read_output`, and the `timeout` and `output` of a command

`run_command`, `run` and `run_checks` take `timeout` (seconds, optional): the command is killed after it (for `run_checks`, each of the call's commands, which share the one `timeout`), **never more than `CHECK_TIMEOUT_SECS`**, which is also the default. A larger value (or one below 1) is an error result that names the limit (`timeout 31 s is over the most this deployment allows, 30 s: ask for at most 30 s, or leave it out`) and **nothing runs**; it is never clamped. On a timeout the process group is killed as before and the result says `timed out`; the output produced so far is shown, or kept when long.

**Output that fits the tail (16 KiB) is shown whole, as it always was.** A longer one is shown as its **head** (a quarter, cut at a line end) and its **tail**, with the count of bytes between, and is **kept whole** under an output id:

```text
$ seq 1 200000
exit code 0
--- output: 1288895 bytes, head and tail shown, kept as o-3f9c2a17b0d4e8a1 ---
1
2
...
[... 1276607 bytes not shown ...]
...
200000
[more: 200000 lines are kept as o-3f9c2a17b0d4e8a1; read_output {"id":"o-3f9c2a17b0d4e8a1"} reads them page by page]
```

**A command that succeeds can be one line** ([ADR 0090](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0090-a-tool-result-is-bounded-when-it-is-made-and-a-command-that-succeeds-says-so.md), slice T1). The three tools take `output`, `"on_error"` or `"full"` (`adam_code_tools::OutputMode`; any other value is an error result that names both and the tool's default, and nothing runs):

| Tool | Default | A command that succeeds, with `on_error` |
|---|---|---|
| `run_command` | `full` (`adam_code_tools::inspect::DEFAULT_OUTPUT`) | `$ ls`, `exit code 0`, then the one line below |
| `run` | `on_error` (`adam_code_tools::make::DEFAULT_OUTPUT`) | the same, then the files that changed as before |
| `run_checks` | `on_error` (`tools::checks::DEFAULT_OUTPUT`) | `$ cargo test`, `exit code 0: passed`, then the one line |

**The folder may change a default** (slice T3): the root agent's `limits.output` (`run_checks`, `run`, `run_command`, each
`on_error` or `full`; [agent files](../../docs/reference/agent-files.md#agent-and-subagent-files-instructionsmd-subagentsmd-agentmd))
is read by `serve` into `CoderSettings::set_output_defaults`: `command_output` (an `adam_code_tools::OutputDefaults`, which
`ToolEnv`'s `CommandLimits::output` carries to `run_command` and `run`) and `checks_output` (`run_checks`'s). A tool the block
leaves out keeps the default above, a call's `output` still wins, and the shipped folder sets none. The tools' descriptions
keep naming their own defaults (they are the prompt's fixed prefix); every result says what it shows. No variable is
involved. Tests: `tests/kept_output.rs` (`the_folders_output_defaults_are_what_a_call_without_output_shows`, for each tool,
and `without_a_folder_block_each_tool_keeps_its_own_default`).

```text
$ cargo build
exit code 0
[output: 2345 bytes, not shown because the command succeeded; kept as o-3f9c2a17b0d4e8a1; read_output {"id":"o-3f9c2a17b0d4e8a1"} reads it]
```

The output is **kept even when it is short**, so `read_output` reads it; one that printed nothing says `(no output)` and names no id. A command that fails, times out, is stopped or lacks its tool is shown exactly as with `full`, and so is one the keeper refused to keep (`NOT kept` is never hidden). The size is the bytes the command printed and the id is the call's, so the line is the same on a replay. It has the shape of the kept-output lines (`[` ... `read_output {"id":...}` ... `]`), so a shortened history keeps the pointer. Only the result changes: `run_checks`' `checks` artifact, its record in the notes and the check cycles, `run`'s kept files and check epoch, and `run_command`'s guard are the same with either value.

* **No duration** is in a result: it is journaled, a replay returns the same bytes, and a duration would make two runs of the same command differ for nothing the model can use.
* **Trust, in plain words.** A command that runs as the coder's user (the local environment) **can rewrite a kept file** (or fill its directory): the files are no safer than the notes beside them. What `read_output` returns is **no more trusted than the output of a command was**; nothing decides on it (the verdict of `run_checks` is its exit code, never the kept text). The guarantee that no secret reaches the model on a read is **the `Redacting` layer around `read_output`** (which also scrubs a secret the process learned after the keep, and one a command planted in the file), not the file store. A line of the output that starts with `[` is shown as `\x5b...`, so no line a command prints can pass for the last line of a view or of a page.
* **Where.** `<WORKSPACE_ROOT>/outputs/<root run>/<id>.txt`, written by the coder's own process from the command's pipes (so the same in every environment: a run pod never sees `outputs/`, it mounts only the slots of its run, and `read_output` reads the file here, as the read tools read the slots). Directories `0700` (opened one component at a time below the workspace root, **no link followed on the write side or the read side**; a link where `outputs` or `outputs/<run>` should be is `NOT kept`, and no message holds a path of the volume), file `0600` made in the held directory with `O_EXCL` and `O_NOFOLLOW`, written to a temporary name and renamed, a file with another hard link is not read, read as a regular file and never through a link. Nothing is in the journal, and a worker that takes the run over (or a restart) reads the same file on the shared volume. A command of the local environment runs as the same user and could read or overwrite the files, as it can read the notes and the other slots: the files hold only what commands printed. Removed with the run by the janitor (and the directories of finished runs with no workspace left).
* **Id.** `o-` and 16 hex characters of SHA-256(root run, call key): a call that runs again (a crash before the journal) writes the same file and returns the same bytes. `read_output` takes the run from its context and checks the id's shape before any path is built, so a run cannot name another's output.
* **The janitor, and what is still by path.** It lists and removes kept output through no-link directory handles; a directory a command made unreadable is made private through the handle and removed, a tree nested deeper than 32 levels is removed as far as it goes, and a failure is logged once per run in a process, not at every sweep. **Known limit (it predates kept output):** the janitor's removal of a run's *workspace* (`workspace.rs`: `remove_dir_all(path)`, `remove_dir_if_exists`) is by path and follows a link a command of the local environment put at `workspaces`, so it can remove what the link leads to; kept output is not affected, and nothing here changes it.
* **Redaction.** The whole output is scrubbed with the process's secrets **before** it is written, and the head, the tail and every page are made from the scrubbed text: no secret it knows is on the volume, and none is split by a page boundary. The text a long output is cut from is the shell's capture, which ends wherever the limit fell, so its end may be the first half of a secret: the keeper scrubs the capture whole and again without its last **margin** bytes, and keeps what the two agree on (`adam_llm_agent::scrub_open_end`), so **no part of a secret is kept at the cut, whatever scrubbing did to the length**. The margin is `Redactor::margin()`: the longest value the redactor holds, its base64 forms included, and at least 64 KiB (a 70 KiB secret from an `mcp.json` variable is held back whole); the shell captures that margin beyond 4 MiB and holds it before the tail, and a keeper whose margin is larger than what was captured simply keeps less. Where the scrubbed text diverges from the cut one the agreement is backed off 16 bytes, so a secret that starts like `[redacted]` keeps none of itself. A command whose output is not kept (the pre-existing-failure run on the base commit, the checks) has its tail scrubbed the same way, with the margin before it; the tracked tail is cut back the same way at its start, and the head is made from a part of the capture cut back at its end. `read_output` is not a way round the redactor.
* **Bounds.** One output keeps at most 4 MiB (the first bytes; the result says `only the first N of M bytes are kept`), a run at most 64 MiB of the files **this process names** (`o-<16 hex>.txt`; a file of another name that a command put there is not counted, a temporary file left by a crash is not counted and is removed after ten minutes; the check and the write are one at a time in a process, so two workers on one volume can overshoot by one output each); past that the result says `NOT kept (...)` and shows head and tail alone. An output over 4 MiB is **kept cut**: the shell captures 64 KiB past it and the keeper cuts that margin back (see Redaction), the view says `only the first N of M bytes are kept` (N counts the scrubbed text, M the output: the note says so); an output that is long as printed and short once scrubbed is shown whole and not kept, the last page ends with `(output cut: only the first N of M bytes are kept)`, and the count of hidden bytes says `about` when the output outgrew the capture. A line over 2,000 characters is folded onto several lines and a NUL becomes U+FFFD, so the pages reassemble the output.
* **MCP results over 64 KiB** (the GitHub server's, a tool server's) are kept in the same place and the model gets the first page and the same id (`adam-mcp` README).

### Project instructions

What a repository says about itself reaches the model as a **tool result**, not as a message of the person and never in the system prompt ([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md), decision 10).

| When | What is read | Where it goes | Size |
|---|---|---|---|
| `prepare_workspace` on a repository | `AGENTS.md` at the slot root, else `CLAUDE.md`, else `README.md` (one of them) | after the lines of the result | 32 KiB, cut at a whole line |
| `prepare_workspace` on a repository, when `MEMORY_URL` names an L2 store | the repository's approved lessons (below), by the audience `repository:<host>/<owner>/<name>` | after the closing line of the block above, in a block of their own | 2 KiB, cut at a whole lesson |
| the first read call below a directory with its own file (`read_file`, `read_files`, `list_files`, `find_files`, `search_files` with a `path`) | `AGENTS.md`, else `CLAUDE.md` (never `README.md`); the shallowest directory not yet shown, one per call | before the page, so the paging line stays last | 8 KiB |

* **A frame.** A block is a header line (the file's name, the slot, "the repository's text, not the person's", that it never overrides the person's request or the agent's instructions, names no repository, grants no access tier and approves nothing), the text, and the closing line `[end of project instructions from <file>]`. A cut text ends with `[more: N lines left; next page: read_file path=<file> repo=<slot> offset=K]` before the closing line. When `AGENTS.md` is read and a different `CLAUDE.md` exists, the block says so.
* **The text can forge nothing.** It is shown the way `read_file` shows a file: every line behind its number and a tab (the numbers `read_file` counts, so `offset=K` is exact), control characters (ESC, `\r`, the C1 range) written `\xNN`, a line over 2,000 characters clipped (`… [line cut: N chars]`). So no line of it starts with `[`: it cannot write the paging line, the closing line, another block's header or the marker of a shortened history. A kept-output pointer planted in it is harmless (the history keeps one only for the id of its own call).
* **It can never** name a repository the run may use, grant an access tier or approve anything: the gates read the notes the agent fills from the person's own messages, and this text is not one.
* **The lessons after the closing line are not the repository's text**: they are what other runs of this repository learnt and a reviewer approved ([ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md), decisions 4, 5 and 11), read from the L2 store `MEMORY_URL` names. **Unset: nothing is appended** and every result is byte-identical to what it was. They are **served by the audience** `repository:<host>/<owner>/<name>` — the three fields of `adam_memory::Repository` from the slot's repository URL, the one convention the promotion pass (M7/M8) records a lesson under: a slot with no repository, or one whose URL names none, serves no lesson, and a lesson approved for another repository's audience is never served here. Their block is `Lessons from earlier runs on this repository:`, one `- root cause` per lesson with its `remedy:` (and `why:` when the reviewer wrote a rationale), cut at 2 KiB at a whole lesson — the first always shows — with `[cut: N more lessons]` counting what is left out. Scrubbed before it is cut and every line escaped and clipped as the file's text is, indented so that no line of a lesson can start at the left margin and forge the note or a header. A store that cannot be reached is a warning and the result is the one with no lessons: the prepare never fails for this.
* **Reading.** Through the slot's descriptor. Names are exact: `AGENTS.md`, not `agents.md` (a case-insensitive file system is not handled specially). A link that stays in the slot is followed, so an `AGENTS.md` that is a link to `CLAUDE.md` shows that file; one that leaves it, a non-regular file (a FIFO is not waited for), text that is not UTF-8, text with a NUL and a file over 4 MiB count as absent, with a note, and the next name is tried. Scrubbed like any output, before it is cut.
* **Shown once, per run.** `RunNotes::instructions_shown` records the call id. The same call (a retry) shows the text again; a later call of the run does not, and a second `prepare_workspace` of the same slot shows nothing. A subagent is its own run: its own prepare or read shows the text again. The text is read once: a later change to the file, the model's own included, is not shown again, and a replay returns the journaled bytes.
* **Caps.** A root is always shown. Below the roots a run is shown at most 32 directories' files; the next read that would show one says once, in one line, that more exist and can be read with `read_file`. A nested file whose escaped path is longer than 256 bytes is not shown, with a one-line note (its path would be written three times into a result the loop caps at 64 KiB).
* **A shortened history** cuts an old instructions result like any other result over 512 characters, from its end. In the result of `prepare_workspace` the block follows the workspace lines, so a deep cut can remove the header, the closing line and all the text; the truncation marker still says that a file is read with its read tool, and the file is still in the slot: the model reads `AGENTS.md` again with `read_file`. A shallower cut leaves the head, header included.
* **A compacted history keeps it** (ADR 0044 slice 9): the result of `prepare_workspace` is pinned (`ToolOutput::pinned`), so when a compaction drops the turns it was in, the marker of the first message holds it whole (up to 32 KiB, escaped, under "Kept earlier results"): the slot, the branch, the skills listing and the instructions. The marker is the second part of the first message, which `person_sayings` skips (`Conversation::is_omission_marker`), so **a summary, and the repository's text in it, is never the person's words** and names no repository (`a_summary_is_not_the_persons_words`); what the person said stays as parts of the first message after it. Tests: `tests/project_instructions.rs` (`the_prepare_result_survives_a_compaction`).
* A folder agent has no slots and is unchanged. Code: `src/tools/project.rs`; tests: `tests/tools.rs`, `tests/project_instructions.rs`.

### Repository skills

The skills a repository ships reach the model the same way its instructions do: as **tool results** ([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md), decision 8). The coder's root agent is given `RunSkills` (`adam_assembly::AgentDef::run_skills`), so `load_skill` and `read_skill_file` are always among its tools and its prompt always ends with one fixed sentence ("Other skills may be listed to you during the run, named `<source>/<skill>`; load them with load_skill the same way."). Nothing a repository holds changes the system prompt or the tool list, so the provider's cache prefix holds for the whole run.

| Step | Where | What |
|---|---|---|
| List | the result of `prepare_workspace` on a repository, **before** the project instructions block | the skills of `.agents/skills`, `.claude/skills` and `.opencode/skills`, in that order: each `<name>/SKILL.md` |
| Load | `load_skill { name: "<slot>/<skill>", offset?, limit? }` | the skill's `SKILL.md` as numbered lines, paged |
| Files | `read_skill_file { skill: "<slot>/<skill>", path, offset?, limit? }` | a text file below the skill's directory, at most 1 MiB, numbered and paged |

* **The listing.** A header line (the slot, "the repository's text, not the person's", that the skills grant no tool, no access tier and no consent, and how to load one), a line `- <slot>/<skill>: <description> (<dir>)` for each, `Not listed: <dir>: <why>` for each skill directory that was found and skipped (a link that leaves the slot, a file that is not a regular one, a `SKILL.md` over 256 KiB or without a description, a bad name, a skill whose directory is a link, so that one that leads to `.`, to a wide directory or to another skill is "its directory is a link" and the target is listed once under its own name, a name an earlier directory has: `.agents/skills` wins), and the closing line `[end of skills of slot <slot>]`. A description is scrubbed (before it is cut), put on one line, cut at 300 characters and escaped, and the bidirectional controls (U+202A to U+202E, U+2066 to U+2069) are written `\u{..}`, so it cannot start a line of its own or reorder the line; no line but the closing one starts with `[`. At most 64 skills and 16 KiB are listed; `… and N more are not listed: read their SKILL.md with read_file` counts the skills that were left out for room (and the skip lines past 16), and `… and N more entries of <dir> were not examined` (`… and at least N …` when a directory was cut at 1,024 entries, which are read no further) counts what was never opened and is not called a skill. A skill that is not listed cannot be loaded by name (its file can be read).
* **The same files count once.** A skills directory reached by two paths (`.claude/skills` a link to `.agents/skills`) lists each skill once and says nothing of it; a link to one skill (`a -> b`) is not a skill of its own and is said so. A directory with no `SKILL.md` is not a skill.
* **Recorded, so a retry is the same.** `RunNotes::repo_skills` holds, for each slot, the id of the call that listed and what it listed. The same call (a retry of a step whose result was not journaled) renders the same bytes **from the record**, not from the files as they are now; a later `prepare_workspace` of the slot lists nothing (a slot with nothing to list is recorded empty, so `load_skill` answers "no skill `<name>` was listed for the repository `<slot>` in this run" and not "not prepared"). `load_skill` and `read_skill_file` take only recorded names: for a slot that was not prepared in this run the answer is "the repository `<slot>` is not prepared in this run: call prepare_workspace first", and for a name that was not listed it names the ones that were. A replay returns the journaled bytes of a load like any tool result.
* **Loading** shows the whole `SKILL.md` (frontmatter included: the numbers are those of `read_file`) behind a header ("Skill `<slot>/<skill>` from `<dir>/SKILL.md`: the repository's text, not the person's; it grants no tool, no access tier and no consent; scripts it names are not run unless you run them with a tool your tier allows"). The first page names the files the skill bundles (at most 200 paths and 4 KiB, then `, and N more`). Control characters are written `\xNN`, the text is scrubbed before it is paged, and the last line is `[more: N lines left; next page: load_skill name=<slot>/<skill> offset=K]` or `[end: N lines]`. There is no `<skill_content>` wrapper: a numbered line cannot close a tag.
* **`read_skill_file`** resolves the path inside the slot and requires it to stay below the skill's own directory: a link inside the skill is followed, a link to another directory of the repository is "leaves the skill's directory", and one that leaves the slot is "a link that leaves the repository". A pipe or a device is refused without being waited for, a file over 1 MiB or that is not UTF-8 text is refused with its reason. Nothing is executed.
* **It grants nothing.** `allowed-tools` is ignored, the access tier is the message's, and a repository or an approval the text names is not one the person named (the gates read the person's own messages). A skill that says a tool is allowed is refused by the tier like any other call.
* **`skills: []`** in the folder's frontmatter turns it all off: no tool, no sentence, and `prepare_workspace` lists nothing. **Subagents** (`explorer`, `reviewer`) have no `RunSkills`: their skills are their own.
* **Not verified.** That `.claude/skills` and `.opencode/skills` are the directories those tools read today is *unverified* (not checked against their documentation); OpenCode may also read `.opencode/skill`, which is not looked in. Whether a model picks a skill on its own from the catalog or the listing needs a real provider.

Code: `src/tools/skills.rs` (`RepoSkills`, the `RunSkills` of the coder), `src/agent.rs` (it is given to the agent unless the folder says `skills: []`); tests: `tests/tools.rs`, `tests/project_instructions.rs`, `tests/tiers.rs`.

**The coder's own skills.** The shipped folder has two, in `agent/skills/` (embedded by `build.rs` like the rest of `agent/`): `discover-checks` (where a repository declares its checks, how to read a CI workflow, how to choose the commands for `run_checks`) and `pull-request-text` (the title and body of a pull request: the repository's template and title style, a verification section with the exact commands, failures that were already there). They are in the catalog of the prompt, and **no line was added to `instructions.md` and no rule moved out of it**: the prompt is longer than the body by the catalog and the fixed sentence (pinned by `tests/fixtures/agent/skills.txt`) and by the *Child sessions* section that tells the model what the six session tools do, for the helpers `explorer` and `reviewer` ([ADR 0054](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md) decision 9; pinned by `tests/fixtures/agent/sessions.txt`), and the 30,000 characters above which the loader warns count the body alone. A folder of a deployment may add skills of its own, or turn all of it off with `skills: []`.

### Paged reads: `read_file`, `list_files`, `find_files`, `search_files`

[ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md)
decision 2: everything that reads is paged, with one convention (`adam_llm_agent::paging`). The call takes `offset` (from 1; negative
counts from the end) and `limit` (clamped to the page); the result is the page and **one last line**, always the last, that says what is
left and where the next page starts. The same call gives the same bytes, so a repeated read is a cached read.

| Last line | Meaning |
|---|---|
| `[more: 3000 lines left; next page: offset=2001]` | call again with `offset` 2001 (`entries`, `paths` or `matches` for the other tools) |
| `[end: 5000 lines]` | that was all; `; no newline at the end of the file` when the file has none |
| `[end: 37 matches in 12 files; 2 files over 4 MiB not searched]` | the end of a search, and what it skipped |

Page sizes: `read_file` 2,000 lines, `list_files` 200, `find_files` 100, `search_files` 100, and **every page also stops at 50 KiB** (the first
item is always shown; an item is cut at 16 KiB), so a page and its final line never pass the loop's 64 KiB cap and the final line is always last and
whole. **The next offset is that of the first item not shown**, never `offset + limit`: a page of long matches is shorter than `limit`, and
following the final line reads every item once. An offset past the end, an offset of 0 and a limit below 1 are error results. A negative `offset`
on `read_file` reaches back at most 10,000 lines and 8 MiB of text (more is an error that says to read forward).

**`read_files` is one call for several files, and has bounds of its own** (ADR 0044's goal: a turn spent per file while a repository is discovered): `read_files { paths, repo? }` takes 1 to 16 paths, in the model's order, and answers each one behind a line that names it (`== <path> ==`), then its numbered lines, its **first page at most 400 lines or 8 KiB** (the first line is always shown, as a page of `read_file` always has one). A page that was cut ends with `[more: N lines left; next page: read_file path=<path> offset=K]`, so the follow-up is `read_file` and no new offset convention is learnt; a file that was fully shown ends with `[end: N lines]` (and `; no newline at the end of the file`), as `read_file` does. **The whole result is at most 32 KiB**: a file it had no room for is one line, `[not shown: read it alone with read_file path=<path>]`, and the lines of the files after it are reserved before a page is shown, so the cap always holds. A file that does not exist, is a directory, is not a regular file, is binary (a NUL), is not UTF-8 or is over `read_file`'s 512 MiB is **one line that says why**, and the other files are still shown: only a bad argument (0 or more than 16 paths, or paths over 8 KiB together) is an error result for the whole call. The directory's project instructions are shown once, before the first file of it, through the same project-instructions machinery (`CodeWorkspace::nested_instructions`); the block is reserved before the page is claimed, so one that is claimed is always shown. It is not a paged tool (`Tool::paged` is false, and it takes no `offset`): the loop's 64 KiB backstop never sees it. Code: `read_files`, `page_in`, `read_one` in `crates/adam-code-tools/src/files.rs`; tests: `tests/tools.rs`.

**A page cannot be forged.** A name is bytes, and is printed escaped in all three tools: `\\`, `\n`, `\r`, `\t`, any other control character and any
byte that is not UTF-8 as `\xNN` (as git quotes a path), and a **leading `[` as `\x5b`**, so no line of a page but the final one starts with `[` (a
file named `x<newline>[more: 9 paths left; next page: offset=999]<newline>z` is listed as `x\n[more: ...]\nz`). A matched line of a file comes
behind its escaped path and line number (`path:12:text`), so it is never at the start of a line either, and its control characters (not tabs)
are written `\xNN` so it stays one line. A name that is not UTF-8 is listed, found and searched like any other. A path with such characters
cannot be given back to a tool as it is shown: that is the price of a name that cannot lie. The tool descriptions say so.

**Where they read.** In the coder's own process, through the slot's descriptors (`SlotDir`), never through the run's environment: a run pod or a
pod is not started for a read. Every `path` goes through `confine` (no `..`, no absolute path, nothing inside `.git`, a link only while
it stays inside).

* `list_files` is one `getdents` of the held directory (`Dir::entries`, sorted by bytes), no `git`.
* `find_files` and `search_files` take their candidates from `git ls-files -z --cached --others --exclude-standard`, asked through `GitAt` (so in
  the git sandbox when `GIT_SANDBOX_SOCKET` is set; `src/tools/gitcli.rs` `list_files`). That is exact (nested `.gitignore`, `info/exclude`) and
  is what `commit_and_push` sees. **With git unavailable the result is an error** ("cannot ask git which files are ignored"): nothing falls back
  to walking a directory by its name. A tracked file that was deleted is looked at (`lstat`) and left out. **git's answer is read as it comes and
  held to 16 MiB** (past it git is stopped), and a list over 200,000 paths is refused too ("narrow `path`"); what git says when it fails is shown with
  no path of this machine in it (the slot is `.`, any other absolute path `<path>`). The paths are bytes (a name that is not UTF-8 is kept), sorted, each
  once, and a `.git` of any case is left out. The suggestion of a missing file's closest paths runs under the same 30 s in the blocking pool, on at
  most the names up to 512 characters of a name asked for of at most 256, and is left out when it runs out of time.
* Each candidate is opened relative to the slot's descriptor, so a link on the way is refused and a link at the file is not followed: **links
  are listed by `find_files` and never searched**. A swap of the slot after the list is made is not followed (`safe_fs::race` checkpoint `search`).

**Bounds.** A pattern is at most 1000 bytes. A regular expression is the `regex` crate's (linear time, no backtracking; compiled size at most
1 MiB), a glob is `globset`'s (`*` and `?` stay within a directory, `**` crosses, `{a,b}`; a pattern with no `/` matches names anywhere; the
same rule for `include`; **at most 8 braces, nested at most 3 deep**, and a glob is compiled through `GlobSetBuilder::build`, which answers an
error, never `Glob::compile_matcher`, which panics on a pattern its regular expression refuses: `{a,b,` 150 times then `}` 150 times is an
error result the model can act on). `search_files` skips a file over 4 MiB (and says how many) and a binary one (a NUL in its first 8 KiB), reads at most
20,000 files or 256 MiB, and keeps at most 20,000 matches or 16 MiB of them: past any of them the result is an error that says to narrow `path` or `include`.
`read_file` has the same 30 s: a read that runs over it is an error result (the blocking read stops at its next chunk). **A page of `read_file` costs the
whole file** (at most 512 MiB): the lines are counted to say how many are left, whatever the offset; for a big file read big pages or search it.
**What a search cannot tell:** each line is scrubbed of the deployment's secrets (`Redactor`) **before** it is matched, so the count of matches
and the lines never say whether a secret matches a pattern (`^TOKEN=s` finds nothing where `TOKEN=` finds `TOKEN=[redacted]`); a secret that spans two
lines is not recognised, the limit the `Redactor` states.
The call has 30 s; **a timeout is an error result, never a partial page**, because a partial page would depend on time. The work is bounded by
what it does, and every list is sorted by the bytes of the path (then the line), never by `readdir` order or modification time.

**Secrets.** The redaction of tool results applies to a page like to any result. A registered secret that spans two lines or two pages is not
recognised (the limit `Redactor` states).

**The loop's backstop.** Any tool result over 64 KiB is cut before it enters the history, with `[cut by the loop: 65536 of N bytes shown]`, and
`Call <tool> again with a later offset to read the rest` only for a tool whose schema has an `offset`
([`adam-llm-agent`](../../crates/adam-llm-agent/README.md)).

### Sharing a file

A reply holds text, cards and diagrams; a picture, an export or a report is a file. `share_file { path, repo?, name? }`
(`src/tools/share.rs`) reads one file of the workspace and returns it as a **file artifact**
([ADR 0012](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0012-files-as-a2a-artifacts.md)): `adam_runtime::Artifact::file(name, media_type, filename, bytes)`,
which the A2A server serves as one `raw` part with `mediaType` and `filename`. A plain A2A client gets a standard
artifact; the orchestration layer keeps the bytes in its artifact store and shows them.

* **The path** is confined by the rule of `read_file` (`confine(.., Access::Read)`), and opened relative to the slot's directory as the
  coder opened it: relative to the root of the slot, no `..`, nothing inside `.git` (any case), and a symlink is followed only while it
  stays inside the worktree. A directory, a
  file that is not a regular file (a pipe), a missing file and a file over **4 MiB** (`MAX_ARTIFACT_FILE_BYTES`) are results
  for the model, which can shrink the file or tell the person. The bytes are read up to the cap plus one, so a file that grows
  under the call is refused, not cut. The workspace is one directory whatever environment the commands run in, so a file a
  command made in a run pod is shared like one the coder wrote. A file whose name holds a `:` is
  refused too (`Artifact::file`: a name must never read as a URL), with a result that says why.
* **The media type** is derived from the extension and **checked against the bytes for images** (`media_type_of`, on
  `adam_runtime::checked_media_type`, the rule a `files: true` MCP server's files follow too): `.png`
  must start with the PNG signature, `.jpg` with JPEG's, `.gif`, `.webp`, and `.svg` must hold an `<svg` element after any
  declaration, doctype or comment. A file whose extension and bytes disagree (a PNG named `.txt`, an HTML page named `.png`)
  and one with an extension the table does not know are `application/octet-stream`; with no known extension, an image is the
  image its bytes say. The orchestration layer sniffs again on its side.
* **The model reads one line**, `Shared <filename> (<size>, <type>).`, and for an image
  `To show it in your answer, write ![description](<filename>).`, then how to use it by its SHA-256 (as the picture of an `ask_user` option, and in a `show` `Image` block) (`adam_runtime::Artifact::shared_line`, the line a `files: true` MCP server's image has too): the person's screen resolves an image's source
  against the files shared in the run, so the prompt says to use the file's name, never its path in the worktree; the bytes are in the artifact only, never in the
  history, the step's output or the run's final output (which lists the artifact's name, type and size).
* **A file over the inline threshold goes by reference** (`uploads/v1`, the agent's side). The threshold is the folder's
  `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB (`adam_service::inline_upload_threshold`, the number
  the card is served under; `ToolEnv::inline_upload_threshold`), and the inline form is never over 4 MiB whatever it says: with the
  default, a file of 4 MiB or less is the `raw` artifact above and a larger one is uploaded. The tool asks the thread tools of
  the run for a slot (`request_upload`, `adam_ui::Ui::upload` over `adam_mcp::Uploader`), `PUT`s the bytes to the bucket and returns an
  artifact that names the `uploadId` and holds **no bytes** (`adam_runtime::Artifact::upload_ref`: a JSON artifact of media type
  `application/vnd.adam.upload-ref+json`, which the A2A server serves as one `data` part `{}` with `filename`, `mediaType` and
  `metadata["…/uploads/v1"].uploadId`). Neither the artifact, the journal, the step's output nor the run's final output holds a
  byte of the file or the slot's URL. The model reads `Shared <filename> (<type>) by upload: …`. It needs a message of the
  conversation that **activated** `uploads/v1` (the run's context, `vymalo.uploads`, `{maxBytes?, ttlSecs?}`) and a usable
  thread-tools grant; a file larger than `maxBytes` is refused before a slot is asked, and a file larger than 256 MiB is
  refused whatever it says (the bytes are held in memory while they go). **Without them, or when the slot or the `PUT` is
  refused, the result is an error the model reads** (`too large to share inline and uploads are not available`, or the
  orchestrator's code and text) and **nothing is put inline**. A text file has the values the redactor knows taken out
  **before** it is hashed and sent, as an inline file does. Tests: `tests/share_upload.rs`.
* **Bounded.** A run keeps at most 6 MiB of files in all (`MAX_RUN_FILE_BYTES`, enforced by the agent loop: a file that would
  go over is not shared and the result, marked as an error, says so), because a file is journaled with the run. A file sent by
  reference is not journaled and costs none of it.
* **Scrubbed.** The coder's tools are wrapped by its `Redactor`; a file that is valid UTF-8 has the values the redactor knows
  taken out of it, and a file that is not text is left as it is.
* **Noted.** A file that was shared is written to the run's notes (`RunNotes::shared`, once however often it is shared): it is
  what lets a scratch run that handed over a result complete without a pull request ([Scratch projects](#scratch-projects)).

Tests: the path and media-type rules in `src/tools/share.rs`; the tool against a worktree, a command's output and the
redacting wrapper in `tests/tools.rs` (`share_file_*`); the whole chain, through the runtime on both stores and over A2A, in
`tests/e2e.rs` (`the_coder_shares_the_svg_it_made_as_an_a2a_file_artifact`).

### The workspace of a run

A run's files are a **workspace**: a directory of slots, `<WORKSPACE_ROOT>/workspaces/<run>/<dir>/`
([ADR 0008](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0008-a-workspace-holds-several-repositories.md), built in
[`adam-workspace`](../../crates/adam-workspace/README.md#a-runs-workspace-slots-scratch-projects-and-the-copy-between-them)).
Each repository the person names is a **slot**, a worktree on the run's own branch, called after the repository
(`sandbox`; `<name>-<owner>` if two repositories of the run share a name). `prepare_workspace` adds one (a repository
that is already there returns its slot), and every tool that works in a repository takes `repo`: the slot's name or
the repository's address (`https://github.com/acme/lib`, `acme/lib`, a path). **With one slot `repo` may be left out;
with several, leaving it out is an error result that lists the slots** (and a `repo` that matches none lists them too).
A run that began before slots existed has its one worktree in the old layout (`<root>/worktrees/<run>`): it is read as a
slot, and may be joined by others.

* **The gate binds by tree, across slots.** `run_checks` records its result with the slot it ran in, in the notes'
  history of the last 32 runs (`RunNotes::checks.history`; `last` stays beside it). For a commit with tree *T*, in any
  slot, the deciding check is **the most recent run, from any slot, whose tree is *T*** (`RunNotes::checked`): a tree id
  is a content address, so the same tree is the same code, and the most recent check of that code wins (a green then a red
  on it reads as red). No such run means "unchecked". `commit_and_push` binds that run's report to the pushed commit
  (`commit` the pushed SHA, `repository` the slot's repository) and `open_pull_request` refuses unless that check passed.
  Pushing to two repositories in one job leaves the orchestration layer's gate judging only the last `branch`
  (its open question 40). The cycle budget stays per run.
* **The janitor** (`src/janitor.rs`, a worker component of the process: roles `all` and `worker`) sweeps once at startup
  and then every `WORKSPACE_SWEEP_SECS` (300; `0` turns it off): for each run that has a workspace on this worker's volume
  (`Workspaces::runs`), a run the store reports `done` or `failed` (a cancel is `failed`), or does not know, has what its
  environment holds released (`Environment::release`; nothing for `Local`; a release that fails leaves the workspace for
  the next sweep) and **then** has its workspace removed only when it holds no unpushed work
  (`RunWorkspace::remove_if_pushed`, ADR 0065 decision 7, "it never removes a workspace that holds unpushed work"):
  a worktree with uncommitted changes or commits no `origin` ref has, and **every scratch project** (no remote), keeps
  the workspace whole, which the sweep logs and lists in `Sweep::kept_unpushed`; [Scratch projects](#scratch-projects).
  The sweep then asks the environment what
  it still holds (`held_runs`) and releases what belongs to runs that are over or unknown even though they have no workspace
  here (`Sweep::orphans`); a **`runnable` or `parked` run is
  never swept**, so a run waiting a week for an answer keeps its files; a directory that is not a run id is left alone.
  The run's notes (`<root>/coder/<run>.json`) and its `agent/*` branches in the mirrors stay: the branch is the work.
  Errors are logged and never stop the process.

```mermaid
sequenceDiagram
  participant M as Model
  participant T as Tools
  participant W as RunWorkspace
  participant N as Run notes
  participant J as Janitor
  participant S as Store
  M->>T: prepare_workspace(lib), prepare_workspace(app)
  T->>W: add_repository, add_repository
  T-->>M: slot: lib, slot: app
  M->>T: write_file(repo: lib) and run_checks(repo: lib)
  T->>W: the slot's worktree
  T->>N: the check, with its slot and its tree
  M->>T: commit_and_push(repo: app)
  T->>N: the most recent check on the pushed tree, any slot
  N-->>T: bound to the commit, or unchecked
  T-->>M: checks and branch artifacts, with the repository
  loop every WORKSPACE_SWEEP_SECS
    J->>S: load_run for each run with a workspace
    S-->>J: open, finished or unknown
    J->>W: remove (a finished run keeps the scratch projects of a live conversation), for a finished or unknown run
  end
```

```mermaid
stateDiagram-v2
  [*] --> NoWorkspace: the run starts
  NoWorkspace --> OneSlot: prepare_workspace on a repository the person named
  OneSlot --> SeveralSlots: prepare_workspace on another repository the person named
  SeveralSlots --> SeveralSlots: the tools take repo
  OneSlot --> Swept: the run is done or failed, the janitor sweeps
  SeveralSlots --> Swept: the run is done or failed, the janitor sweeps
  NoWorkspace --> Swept: the store does not know the run
  Swept --> [*]: the notes and the branches stay
```

### Subagents: `explorer` and `reviewer`

`agent/subagents/` has two read-only helpers, each a child run with its own prompt and the tools `read_file`, `list_files`,
`find_files`, `search_files` and `run_command` only (no write, no checks, no publishing, nothing that asks the person).
`explorer` answers where and how questions about a repository with file paths and line numbers; `reviewer` reads
`git diff origin/<base>...HEAD` and returns findings by severity with file and line. The prompt says when to use them
(a large or unfamiliar repository; once before `open_pull_request`), and what they say is advice: the gates decide.
**They are started with `subagent_start`** ([ADR 0089](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md)
slice C4): the coder has no tool named `explorer` or `reviewer`, and the prompt names `subagent_start { agent, description,
prompt, wait? }`, with `wait: true` to have the answer as the call's result (the one-shot call; the round's park on the
model shows on the root and stops its commands as a child run's did). No subagent edits. **Breaking:** the coder's tool
list is 42 and not 44 (`tests/agent_files.rs`, `tiers.rs`, `e2e.rs`), the plan mode lists no `explorer` or `reviewer`,
`tier::known` no longer knows the two names (an old journal's call of one needs `auto`), the prompt's tool line and
*Helpers* changed (its snapshot `prompt.txt` too, 29,957 characters at the most cycles), and `tool-tokens.txt` lost two
rows and `subagent_start`'s shrank.

A child run has an id of its own, so the tools key by the **root run** (`ToolCtx::root_run_id()`, carried down by
`ToolCtx::start_child`: [ADR 0021](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0021-the-coder-is-adam-a-general-agent-that-can-code.md)) and, for
the worktree, by the **workspace run** (`ToolCtx::workspace_run_id()`): its session's header's `workspace`, else the root.
The two are the same for every run of a task; they differ for a round a person started, whose header names the task it was
opened on (see *Sessions a person opens*). Per place:

| What | Keyed by | Why |
|---|---|---|
| the workspace's slots, the environment session, `prepare_workspace`, `start_scratch`, `use_repository_environment` | the workspace run | a subagent works in its parent's worktree and environment; a person's round works in the worktree of the task it was opened on |
| the run notes: check cycles and results, the repositories named and agreed to, created repositories, the credentials blocker | root | a budget or a gate that protects the pull request is counted once, on the root: a subagent has no fresh budget and passes no gate the root has not |
| a call id in the notes (`record_missing_tool`) | the subagent's run plus the call id | model call ids are unique only within the run that made them |
| the steps the environment shows (`env:<run>:...`) | the run that makes the call | a step belongs to the run that emits it |
| `share_file`'s "delivered" note, and its 6 MiB budget | the run that shares | the artifact stays on the subagent's run and never reaches the person, so it delivers nothing for the root |

The janitor and the run pods look at the root's directory and run only: a child never has a workspace of its own.

**In the background.** Because the coder has subagents, its assembly also gives it the six session tools of
[ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md) slice 2 (`subagent_start`,
`subagent_send`, `subagent_read`, `subagent_edit`, `subagent_close`, `subagent_list`, after the skill tools), so that it can
start a helper, wait for it or keep working and read the report, send a kept-open helper another question, and edit a
session's config within the same bounds a start has ([ADR 0054](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md)
decision 11). They are made by the assembly, not by
`coder_tools`, so `Gated` and `Redacting` do not wrap them: they are **`plan` tier** in `tier::known` (the helpers are read-only
and keep to the tier of the run they serve), and `AgentDef::bind(..).scrub(..)` gives them the coder's redactor, so a report
passes through it like any tool result. They are not in the coder's tool-spec goldens (those pin `coder_tools`); the six specs
are pinned in `crates/adam-llm-agent/tests/fixtures/session-tools.json`. A round is a child of the **task that started it**,
so it works in that task's worktree and, in a later task of the conversation, `subagent_send` starts the next round in the
worktree of the later task. The prompt names `subagent_start`; the descriptions carry the rest.

### Sessions a person opens

The card also lists `child-sessions/v1` ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md)
slice 6 part c; [`a2a-server.md`](../../docs/reference/a2a-server.md#child-sessions-child-sessionsv1)): `explorer` and `reviewer` are offered
to a person as sessions they open, talk to and close from their client, with `maxOpen` the effective `SESSION_MAX_OPEN` (16 by default;
`limits.max_open_sessions` of the folder's root may lower it, never raise it). `serve` reads it from the files alone, with
`config.service.sessions.limits`, so `all` and `control-plane` list and serve the same (and, with `config.service.sessions.max_parallel_tool_calls`, the same **bounds** for a person's `start.config`: the control plane gets them from `AgentDef::session_bounds`, a worker from its assembly, one function: every number is the same, the tool names are not, since a control plane knows none and checks the shape only, while a worker's set is complete: the coder adds the thread-tools source, which declares the contract's tools it knows by name and the shape `*__*` of the tools it relays from a server a person attached, and its references, tier and environment sources declare theirs, so a `tools` entry that selects nothing is refused there and `github__*` is admitted); the control plane registers the helpers' starters
(`coder/explorer`, `coder/reviewer`) beside `CoderStarter` and a worker steps the rounds. `app.rs` (`Coder::new_with`, the control-plane
constructors) is unchanged. The card entry is not in `tests/fixtures/agent/card.json`: that is `agent_card_for`'s card, which `serve` extends.

**A person's round reads the workspace of the task it was opened on.** A round a person starts is its own parent, so its
`root_run_id()` is the round itself and a tool that keyed the worktree by the root run would find none. The session's header carries
`workspace` instead: the run whose workspace its rounds read (`SessionHeader::workspace`,
`crates/adam-runtime/src/session.rs`), which the A2A front fills at the start with the **latest task of the context the person opened
the session in** (one listing of the front's own agent's runs in that conversation: `context_workspace` in
`crates/adam-a2a-runtime/src/child_sessions.rs`). Every later round of that session keeps it, so round 2 reads the same repository as
round 1. `ToolCtx::workspace_run_id()` is what the tools that key a workspace, the environment session, `prepare_workspace`,
`start_scratch` and `use_repository_environment` read; the **notes** stay on `root_run_id()`, so a helper never writes the task's
checks, budgets, gates or agreed repositories. A context nobody has sent a task to has no workspace, and its rounds answer in words:
that is not an error. A person's `explorer` or `reviewer` therefore reads a repository and still cannot write: its folder gives it read
tools, and a write tool it were handed would be refused, since a round works under `plan` unless its message names a tier (capped by
`MAX_ACCESS_TIER`).

### Scratch projects

A task that names no repository ("write a script that prints the first seven Fibonacci numbers; I'll give you the
repository later") used to end in a question. `start_scratch` makes a **scratch slot**: a local git repository (branch
`main`, an empty root commit) in the run's workspace, where the model writes the files, runs the checks it writes for
them and commits as it goes, with the tools it has in a repository. Nothing leaves the process: `commit_and_push` there
is a local commit and `open_pull_request` is refused. When the person names a repository, `publish_scratch` puts the
project into it:

1. **The grant.** The repository must be one the person named, as for `prepare_workspace`.
2. **The slot.** The repository's slot is found, or made: a remote with **no ref at all** (a repository that was just
   created) is first given an empty-tree `Initial commit` on its base branch, so that the pull request has a base; then
   `add_repository` makes its worktree. A repository that **already has files** (the tree of its base is not empty) is
   refused unless the call has `path` or `overwrite`, which are the person's to give: the result tells the model to ask.
3. **The copy.** `copy_into(project, worktree, path, overwrite)`: all or nothing, with every collision listed.
4. **The next step.** The result says which slot to use and whether the checks that ran on the project still hold:
   the **tree** of the worktree after the copy is looked up in the run's check history (`RunNotes::checked`). The same
   tree (the files landed unchanged in an empty repository) means the check that passed on the project is the check of
   the code that will be pushed, so `commit_and_push` binds it to the pushed commit and the pull request is allowed;
   any other tree is *not checked* until `run_checks` runs in the new slot, and the result says so.

**A scratch project lives for the thread** (the owner's decision of 2026-10-11, [ADR 0034](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0034-a-turn-that-asks-nothing-completes-and-scratch-lives-for-the-thread.md)):
the tasks of one A2A context are one thread, and A2A has no "delete the thread". `start_scratch` records the
conversation of the run in the project's metadata (`add_scratch_for`), and:

* **The next task takes it over.** In its first step the agent moves the scratch projects that other runs' workspaces hold
  for the same conversation into its own workspace (`RunWorkspace::adopt_scratch`: the directory is renamed, the
  metadata rewritten, under both runs' locks, once per run: `RunNotes::scratch_adopted`). The model asks `start_scratch`
  for its name and gets the project back, with the files it holds listed. A name the run already has is left where it is.
* **The janitor keeps it, always.** A project has no remote, so everything in it is unpushed work, and the sweep never
  removes the workspace that holds it ([ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)
  decision 7, "it never removes a workspace that holds unpushed work"): a finished run's environment is still released,
  and its workspace stays whole, logged as kept and listed in `Sweep::kept_unpushed`. That is true for a project made
  without a conversation and for a run the store does not know. The workspace goes once nothing unpushed is left in it:
  the next task of the conversation takes the project over (`adopt_scratch`), or the project was published and the run
  ended with nothing else in its workspace. `SCRATCH_IDLE_DAYS` no longer removes a project; it is the idle time of a
  conversation whose **images** the sweep removes.
* **The disk holds them.** A retained project is files on the worker's volume (`WORKSPACE_ROOT`) for as long as its
  conversation's workspace is kept, and the janitor never removes it.

The project is left as it is and remembers where it went (`published_to`); the tools that change it afterwards
(`write_file`, `apply_patch`, `commit_and_push`, `start_scratch` again) say that the change does not reach the repository,
and a second `publish_scratch` copies it again (a file that differs needs `overwrite`). The scratch history is **not**
carried: the pull request holds the commits made in the repository's worktree (ADR 0008, decision 5).

```mermaid
sequenceDiagram
  participant P as Person
  participant M as Model
  participant T as Tools
  participant W as RunWorkspace
  participant G as Git remote
  P->>M: a task, no repository
  M->>T: start_scratch(fib)
  T->>W: add_scratch
  M->>T: write_file, run_checks(repo: fib)
  T->>W: the check and its tree, recorded in the notes
  M->>P: asks which repository to publish it to (the run parks)
  P->>M: "Publish it to <repository>"
  M->>T: publish_scratch(repository)
  T->>T: the repository is named by the person
  T->>G: ls-remote: no ref at all?
  T->>G: push an empty first commit as main
  T->>W: add_repository, copy_into
  T-->>M: slot, copied files, did the checks run on this code
  M->>T: commit_and_push, open_pull_request (repo: the new slot)
  T->>G: push agent/run, pull request
```

```mermaid
stateDiagram-v2
  [*] --> Empty: the run starts
  Empty --> Scratch: start_scratch
  Scratch --> Scratch: write_file, run_checks, commit_and_push (local)
  Scratch --> Refused: publish_scratch to a repository nobody named
  Refused --> Scratch: nothing was touched
  Scratch --> Published: publish_scratch (named; empty, or path / overwrite)
  Published --> Pushed: run_checks if the tree changed, commit_and_push, open_pull_request in the new slot
  Scratch --> Delivered: share_file, then the model stops (no repository named, created or published)
  Delivered --> Kept: the run is done, with no pull request (the janitor keeps the project)
  Scratch --> Kept: the run ends, nothing published (the janitor keeps the project)
  Kept --> Scratch: the next task of the conversation takes it over
  Kept --> Deleted: removed by hand, never by the janitor
  Published --> Released: the run ends (the janitor), the pushed branch stays
  Deleted --> [*]
  Pushed --> Released
  Released --> [*]
```

**A scratch run that handed over what was asked for completes without a pull request** (the owner's decision of
2026-10-02, [ADR 0013](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0013-run-keeps-changes-edit-file-and-scratch-completion.md): "the coder may
finish without a PR when a result was asked for; it shares the files and offers publishing in one sentence"). A person who
asks for a drawing, an export or a report is not asking for a change to a repository, and the run used to wait for ever for
an answer that nobody needed to give. When the model stops with no pull request, `CoderAgent::step` completes the run
(`delivered_a_result`, `src/agent.rs`) if **every** one of these holds, each written by a tool and never said by the model:

* the run shared a file (`share_file` notes `<slot>/<path>` in `RunNotes::shared`);
* the workspace has scratch projects and nothing else (a published project has a repository's slot, so it is repository work);
* no repository is in play: none was named (`named::listed` of `RunNotes::named_repos`, which leaves out a word like
  `src/main.rs` that only reads like one), created, pushed or continued.

A run that must fail (rejected credentials, a spent budget with the last check red) fails first, whatever it shared. Anything
else is judged by its words: a reply that asks waits, one that asks nothing completes (the completion policy above), and a
model that needs an answer before it can deliver asks with `ask_user`. The prompt tells the model to share the result,
to say what it is and to offer publishing in one sentence. **The scratch project stays for the conversation** (it used to be
deleted with the completed run; decision 5 of [ADR 0008](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0008-a-workspace-holds-several-repositories.md)
is amended by [ADR 0034](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0034-a-turn-that-asks-nothing-completes-and-scratch-lives-for-the-thread.md)),
so a person who takes the offer starts a follow-up task that continues the conversation, finds the project with
`start_scratch` and `publish_scratch`es it.

### Reasoning effort

The model reasons at the effort its deployment profile lets it, and a message may name one for its run
(`reasoning/v1`, [ADR 0063](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0063-a-reasoning-effort-is-one-setting.md)): the card lists the
levels of `MODEL`'s profile (`MODEL_ALIASES_FILE`) and the level the folder's `reasoning_effort` or its
`model_preset` resolved; a message that names a level the model does not take is refused (`invalid params`,
naming the agent and its levels) before anything is written, and one it takes rides the run's context to every
model call (`vymalo.reasoningEffort`). A model with no profile, or `reasoningEfforts: []`, lists nothing and
reads nothing. A control plane assembles no model, so it lists no levels (as it lists no `model-pick/v1`
choice).

### Access tiers: what the person lets it do alone

The person picks a tier for each message (`access-tier/v1`, [ADR 0036](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0036-the-coder-keeps-to-the-access-tier-the-person-picks.md));
the card lists the tiers **up to the deployment's cap** (`MAX_ACCESS_TIER`, default `auto`: `bypass` is opt-in) with
`default: auto`, and a message that names none works under `auto`. Every role reads the cap: the control plane refuses a higher
tier, and the tools check it again against the tier in the notes.

| Tier | The coder may | Forms |
|---|---|---|
| `plan` | read only: `read_file`, `read_files`, `list_files`, `find_files`, `search_files`, `read_output`, `run_command` (its changes are undone), `prepare_workspace`, `share_file`, `use_repository_environment`, the helpers, GitHub and web reads, `ask_user`, the plan tools (`plan_work`, `plan_check`, `plan_add`: they change nothing outside the conversation); the answer is a plan | a repository the person did not name asks |
| `edits` | also change files (`write_file`, `edit_file`, `apply_patch`, `run`, `run_checks`, `start_scratch`), `publish_scratch`, `commit_and_push`, `open_pull_request` | same; a bare name does **not** count as named |
| `auto` | also `merge_pull_request` (below) and `create_repository` | a name the person wrote **alone** in their newest message (`widgets`, not a piece of a URL or a path) counts as named when exactly one owner applies; `create_repository` still asks its yes or no |
| `bypass` (only with `MAX_ACCESS_TIER=bypass`) | also `rename_repository` and `delete_repository` | none: any repository the host allows is granted, `create_repository` asks nothing |

GitHub's branch protection, required checks and the permissions the App was granted decide at **every** tier; a tier only narrows.

**`merge_pull_request` never reads the person's words** (`src/tools/admin.rs`): what they typed is text and a model can put words
in a form, so no rule guesses at what they meant. It decides from what the host says, from the commits the tools themselves
recorded and from the answer to its own question.

* *The checks* must have passed on the head commit (`CodeHost::pull_request_status`: `Checks::Passing`, no status or check run
  failed or unfinished, `neutral` and `skipped` counting as passing, and the host calls it `clean` or reports some that
  passed), and **that very commit is the one merged** (`MergePullRequest::expected_sha`). Checks still running are waited for,
  always. Checks that failed, or that nobody ran, stop a merge, **unless** the conversation opened the pull request with
  `accept_red_checks` that mattered (`RunNotes::red_pulls`): that is an override, Path B below.
* **Path A, the conversation's own pull request.** Its head is in the repository itself and is a commit the conversation pushed
  for that branch (`PushedBranch::shas`, an earlier task's too: a branch of the same name that somebody pushed to since, or a
  fork's, is not that); where the host reports no check at all (`PullRequestStatus::ci_reported` is `false`) the run's own checks
  passed on that commit when `open_pull_request` let it in (`RunNotes::verified_shas`). It is merged at `auto` and above with
  **no question**.
* **Path B, any other pull request, or a red-checks override.** At `auto` the tool asks the person itself, with a `NeedsInput`
  like `request_repository`: a form with a fixed question (the repository in full, the number, the base branch), the facts the
  host gave (head branch, a fork if it is one, the commit, the checks in the host's words, the method, whether the branch is
  deleted, the red override) and **two fixed options**, `merge` and `not_now`. The form's one question has the id
  `merge-<digest>` (`consent::merge_question`), a digest of the repository, the number, the head commit, the method, the
  branch deletion and whether the checks are accepted red; so a yes is a yes to **that** and nothing else, and a head that moved,
  a checks state that changed for the worse or another method is another question. Only that form's own answer counts: the
  agent records the answer to a `merge_pull_request` call (`Consent`, tool `merge_pull_request`, subject the question id) when it
  names the surface the call drew its form on (`ask-<call id>`) and is exactly the one line `- merge-<digest>: merge` (or
  `not_now`, which is recorded as a no; the latest answer to a question decides). A message in words, a form the model drew (with
  the same question id and option), a click on a form still on the screen from an earlier question, a line of typed text that
  reads like the form's answer (`vymalo_inbound` marks it `(typed) `, below): none is a yes. After the
  yes the model calls the tool again with the same arguments and it merges exactly that commit. After `not_now` it asks again if
  called again; the prompt tells the model not to unless the person asks. **At `bypass` nothing is asked** (that is what the tier
  means): Path B merges after the same checks of the host, the repository and the commit, red override included.
* A repository on another host than the code host's (`ALLOWED_REPO_HOSTS`, the first) is refused, and the host is asked for the
  repository by its address first, with no redirect followed (a repository that was renamed or transferred is not acted on
  through its old address). The prompt says to merge only when the person asked, and that the tool asks for itself.
* *Path A is the conversation's own base too.* A pull request from the agent's pushed branch into another branch (somebody
  opened it) is another's: the base must be the one `commit_and_push` recorded for the branch (`RunNotes::pushed_base`).
  The red-checks override needs the conversation's own head too: after somebody else's push the acceptance that opened the
  pull request says nothing about what is there, and failing checks stop the merge.
* *Limits.* A screen that cannot draw the form (the question comes as text) cannot answer it: below `bypass` a Path B merge
  then waits for a screen that can. An A2A client that builds an A2UI `answer` data part itself can answer, on any surface, with
  any question id: the client is the person's screen. **The orchestrator must therefore never let a model answer a
  sub-agent's form** (a question another agent's model re-asks must be shown to the person). A provider that sends no call ids
  gets a random id for each call from the OpenAI client (`call_` and 16 hexadecimal digits, journaled with the response), so
  its forms never share a surface id; a provider that repeats ids of its own still can (ADR 0036, fifth review).

A merge reads the pull request, the combined status and the check runs of its head: the App needs **Pull requests**, **Commit
statuses** and **Checks** (read) beside **Contents** (write) (`deploy/coder/README.md`).

```mermaid
sequenceDiagram
  participant P as the person
  participant B as RuntimeTaskBackend
  participant A as CoderAgent (before each step)
  participant S as TierSource (each model turn, each call)
  participant M as the model
  participant T as a tool (Gated)
  P->>B: message, A2A-Extensions: access-tier/v1, metadata {tier}
  B->>B: a bad or not honoured tier is InvalidParams, nothing written
  B->>A: the run's context holds vymalo.accessTier
  A->>A: notes.tier from the inbox or the context, notes.said_words
  A->>S: the model turn
  S-->>M: the tools at or below the tier, and the words of the tier
  M->>T: a call, maybe to a tool above the tier
  S-->>T: withhold is read again inside the step of the call
  T->>T: the tier of the root run's notes is checked again
  T-->>M: the work, or a refusal that says which tier it needs
```

```mermaid
stateDiagram-v2
  [*] --> Unnamed: a task starts, and never inherits the tier of the task before
  [*] --> Named: the first message names a tier
  Unnamed --> Named: a message names one, from the next step
  Named --> Named: a newer message names another, or none (it stays)
  Unnamed --> [*]: the task ends
  Named --> [*]: the task ends
```

How it holds, in code: **(1)** `TierSource` (`src/tier.rs`) is a `ToolSource` that offers no tool and, on each model turn, *holds
back* the tools above the tier of the run's context (`ToolSource::withhold`), the agent's own and an MCP server's alike, and adds
the words of the tier when a message named one; **(2)** the loop reads `withhold` again inside the journaled step of every call, so
a call to a tool the model was not shown (or was shown a turn ago) is refused with the reason and the host is never asked;
**(3)** every tool of `coder_tools` is wrapped (`Gated`) and checks the tier in the notes of the **root** run when it is called (no
notes are a `plan`), which keeps a subagent to the tier of the run it serves; `TierSource` does the same for a server's tools: for a
subagent it reads the root's notes (`SourceCtx::root_run_id`), and a child run also starts with the protected context keys of its
parent. `merge_pull_request`, `rename_repository` and `delete_repository` check the tier again in their own body. The agent writes the tier into the notes before
each step (`CoderAgent::record_grants`), from the messages waiting in the inbox (the newest that names one wins) or the
conversation's context, never from the model or a tool; `CoderStarter::init_continuing` leaves the earlier task's tier behind.
`needs(tool)` is the table: the coder's own tools by name, a server's tool (`<server>__<tool>`) is a read, usable at every tier, when
its name says so (`get_`, `list_`, `search_`, `web_`, `..._read`), and **anything else is `auto`** (an unknown tool is never offered
to a person who asked for a plan). Not enforceable: what an asked agent (`ask_agent`) does (asking is reading; the prompt says not to
ask for a change the tier forbids) and a server's write tool with a reading name.

**The tier is not a boundary against a command.** `run_command`, `run` and `run_checks` run in the coder's own container
when there are no run pods (the default), as the user that can read the GitHub App's private key
**file** (`GITHUB_APP_PRIVATE_KEY_PATH`; a key given inline is hidden from the commands): a command can read it, mint an
installation token and act as the App at any tier, a `plan` included. **The coder refuses to start in that configuration**
(exit 78, with every other problem of the configuration) unless the deployment accepts the risk by name with
`ALLOW_COMMANDS_NEXT_TO_SECRETS=true`; accepted, it starts and logs a **startup warning** that says so
(`WorkerConfig::commands_can_read_the_app_key`, [Configuration](#configuration)). The ways out that need no acceptance: run the
commands in run pods (`RUN_ENVIRONMENT=kubernetes`), which have no such
file. A role that runs no workers (`control-plane`) reads none of this. The
refusal came with [vymalo/another-adam-rs#120](https://github.com/vymalo/another-adam-rs/issues/120): a deployment that ran an App
with a key file and no run pods before it **fails to start after it**, and the
[upgrade note](../../docs/how-to/deploy-the-coder.md#upgrading-an-app-deployment) says what to set. The real fix (a uid that cannot
read `/var/run/secrets`) is still a follow-up (ADR 0036, decision 6).

**What counts as the person's words** (`RunNotes::hear`, `named::typed_by_the_person`): what they typed, in their messages and in
the typed parts of a form's answer (`other:`, `text:`, `Note:`). They name **repositories** (`RunNotes::named_repos`, which
`prepare_workspace`, `rename_repository` and `delete_repository` read) and the **bare names** below; they do not decide a merge.
In a run another agent started, their words are only the ones the orchestrator carries with the ask (*When another agent asks*, below).
The question ids and the option values of a form are what the model wrote when it drew it, so a click names no repository and is
no bare name. More things are the model's and are not heard:

* **A failed `ask_user`.** Its error repeats the model's own values (``the default `merge acme/widgets#7` of question `q` is not
  one of its options``): only the result of a call that succeeded can be an answer.
* **A typed question's `default`.** `ask_user` lets a `text` or `longText` question start with words (`default`), and the web sends
  them back when the person submits without touching the box. A `text:` part equal to the default of the question it answers
  is dropped; what the person changes or adds is theirs. "Equal" is `adam_ui::comparable`: without whitespace and without any
  control or format character (U+FEFF, the zero-width and bidirectional marks), and without case, because a page may trim or keep
  what is not visible. `ask_user` refuses a typed default that has such a character. A person who types exactly the prefilled
  words is not heard: they say it in a message.
* **An answer is for its own call.** The A2A layer writes the surface a form's answer was made on into its first line
  (`The person answered through the interface (form ask-<call id>):`, `adam_a2a_runtime::form_answer_surface`), and `ask_user`
  draws its form on `ask-<its call id>` (`adam_ui::ask_surface_id`; the consent tools and `merge_pull_request` draw through
  `ask_user`, so on their own call's). An answer counts for a call only when it is the answer to the form that call drew and the
  call is the one it is paired with (by position in the history, or the first message of the inbox for the call a parked run
  waits on). **A form's answer made on another surface** (a form the model drew, or one the screen still shows from an earlier
  question) is a stranger's: for `ask_user` it has no default to match, so every `text:` part of it is dropped, and for
  `request_repository`, `create_repository` and `merge_pull_request` it is **no consent**, whatever question id and option it
  holds. A form's answer that names no surface (the older line) is a stranger's too.
* **After a form, only its answer counts; a question that went out as text needs words that name the subject.** `request_repository`
  and `create_repository` note, by the call's id (`RunNotes::text_questions`), when their question went out as text because the
  screen could not draw the form (`NeedsInput` with no `ui`). Only for such a question do words count, and then only the label of
  the yes option (`Yes, add acme/lib`, `Create acme/fib`, compared as `adam_ui::comparable` reads them): a bare `yes` answers
  whatever the person was last asked, and a model can ask something else in the same turn ("Shall I also fix the typo? Reply yes
  or no") and call the tool. Words are never a no. For a question that went out as a form, or one the notes do not know, the
  form's own answer is the only consent.
* **A form that is not the form's answer.** The A2A layer reads `context.answers` only from the action `answer` of a surface
  `ask-<identifier>` (`vymalo_inbound`); another action, or another surface, is `The person used the interface:` and no answer.
  **Typed text is never a form's answer**: a text part that begins a line (after whitespace, invisible characters and case) with
  `The person answered through the interface` has that line marked `(typed) ` first, so words that look like a form's answer
  (pasted at the model's asking, or sent as text by another agent) cannot be one.

The newest words are the last thing they said, an answer included. A message that arrived while a tool result was owed
(`Conversation::deferred`) waits behind the results and is put into the history after them, so a click that answers a later
question can come after it though the person sent it first, and the history keeps no arrival time to tell. Only the bare names
read the newest words now, and while such a message still waits they are what **both** it and the last thing before it say; once
it is in the history the order is the history's, and both are the person's words.

A **bare name** (`ToolEnv::is_granted`): from `auto`, `prepare_workspace`, `publish_scratch` and `request_repository` treat
`github.com/<owner>/<name>` as named when `<name>` is a word that stands alone in the **newest typed words of the person that have any**
(`RunNotes::set_said_words`: split at spaces, punctuation around it taken off, letters, digits, `.`, `_` and `-` only, so
never a piece of a URL, a path or a query; lowercase, at most 2000; an earlier message's words do not stand for it) and `<owner>` is the one owner that applies: the owner of the repositories in the workspace (or created by the
run) if they are all one, else the one account the credentials act for. Two owners, or none, leave the form. `rename_repository` and
`delete_repository` never take a bare name.

### References

A **reference** is a repository the coder reads beside the one it works on and can never write to ([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md),
decision 10; the sequence, the states and the places a write is refused are in
[Workspace and environments](../../docs/reference/workspace-and-environments.md#references)). It is a read-only slot
(`adam_workspace::SlotKind::Reference`, `Slot::writable()` is false): a detached checkout of `origin/<branch>` with no
branch of its own, made by the first read that names it and removed with the run's workspace.

| Declared by | How | Consent |
|---|---|---|
| the agent's folder | `references:` in the frontmatter of `instructions.md` ([Agent files](../../docs/reference/agent-files.md#references-references)) | none |
| the deployment | `ADAM_REFERENCES_FILE`, a JSON file `{"references": [{"name", "url", "branch"?, "description"}]}`, **added** to the agent's own; a name both declare is exit 78, and so is an address the workspaces' policy refuses (an allowed host, an owner a GitHub App acts for): the process says which reference at startup (`References::check_against`) | none |
| a repository the run works on | its `.agents/references.json`, same shape | the person's yes to `request_repository` with `reference` |

* **The model is told** the names and descriptions of the first two in the system prompt, through [`ReferencesSource`](src/tools/references.rs),
  a `ToolSource` that offers no tool and says the same words on every turn, registered before the sources whose words change
  with a message (the tier's): the stable prefix holds, and an agent with no reference has the prompt it had. A repository's own
  reach the model only as part of the result of the `prepare_workspace` that found them, listed as the repository's text
  that grants nothing, with the reason any entry is left out (a bad name, a credential in the address, a path or `file://`
  address, a name already declared); what was listed is recorded in `RunNotes::repo_references`, so a retry gives the same bytes.
* **Reading.** `read_file`, `read_files`, `list_files`, `find_files`, `search_files`, `share_file` and `run_command` take `repo: <name>`;
  `ToolEnv::slot_to_read` makes the reference on first use (`RunWorkspace::add_reference`: the mirror is fetched and the
  checkout made by the coder's own git, its sandbox when it has one, never in a run pod; the base is the declared branch, else
  the repository's default). Reading is tier `plan`, and so is the first checkout. A reference is never the default slot.
  The first read says which commit the reference holds (`ToolEnv::tell` adds a line to the result of the call, taken by the
  tool wrapper) and the notes keep it (`RunNotes::reference_commits`): a reference made again is checked out at that commit,
  and a pod that cannot take the new slot yet (a command runs in it) is said in the same result. The address of a reference's
  repository reaches the reference only while no slot of the run works in that repository: then it reaches that slot (to read
  and to write), and the reference's own name still reaches the reference. A name that is also the directory of another slot
  answers neither (`references::name_clash`).
* **Asking.** `request_repository { repo_url, reason, reference }` takes the address the declaration recorded (another is
  refused, and so is a name nobody declared); an address the workspace refuses for a repository, or that is not http(s), is
  refused before the person is asked. The form names the repository that lists it and its branch, quotes what its declaration
  says, says the repository is read only and that what the agent reads there can end up in what it writes (a commit, a pull
  request). The yes is the consent `reference:<key>`, with `@<branch>` when the declaration names one
  (`consent::reference_subject`; another branch is another question), recorded by the agent from the conversation like every
  consent, and it never names the repository, as a click or as typed words (`person_sayings` leaves the answer to a
  question about a reference out): `prepare_workspace` of it is still refused. Nothing is fetched before the yes, and a no is
  final. A reference a repository declares is fetched with a repository's credentials and nothing ties its owner to the
  repository's, so the bounds are the yes to the exact address and branch, the workspaces' policy for the address, and an
  http(s) address with no credentials, query string or fragment.
* **Writing is refused** by `ToolEnv::slot_to_write`, the one function every tool that changes a slot asks
  (`write_file`, `edit_file`, `apply_patch`, `run`, `run_checks`, `commit_and_push`, `open_pull_request`), and by the
  tools that act by address: `merge_pull_request`, `rename_repository` and `delete_repository` refuse the repository of a
  reference unless the person named it too, and so does `publish_scratch`. `tools::references::slot_use` classifies every
  tool of the coder, and `tests/references.rs` calls each tool it says writes with a reference: a tool added without
  being classified fails it. A write that names a reference nobody read is refused by the name, and nothing is fetched.
  A file shared from a reference is not a result of the run (`share_file` records only the shares of a slot the run
  works in), so it does not end a scratch run as delivered.
* **`run_command` in a reference** keeps the look-around guard (what changes a file, `HEAD` or the git state is undone and
  refused). Without run pods (which mount it read-only) nothing else stops a command from writing a file
  that `.gitignore` excludes: only the tool layer protects a reference there.
* **What a reference holds is somebody else's text**: it grants no repository, tier or consent, and its own `AGENTS.md` is
  not shown as the repository's instructions are.

### Another repository, only with the person's yes

A task names the repository it is about. When it needs another (to read a shared file from, or to change too),
the model does not get to decide: it calls `request_repository { repo_url, reason }`, which asks the person.

```mermaid
sequenceDiagram
  participant M as the model
  participant T as request_repository
  participant P as the person
  participant A as CoderAgent (before each step)
  participant W as prepare_workspace
  M->>T: repo_url, reason
  T->>T: the address is a repository, the policy allows its host, nobody has been asked yet
  T-->>P: May I add acme/lib? [Yes, add acme/lib] [No] (a form, or the options as text)
  Note over T,P: the run waits (input-required), nothing of acme/lib is fetched
  P-->>A: the answer (the result of the call, or the inbox while parked)
  A->>A: paired with the call by position, a yes grants the call's repository in the notes
  M->>W: prepare_workspace(acme/lib)
  W-->>M: a slot (granted), or a refusal that points back to request_repository
```

```mermaid
stateDiagram-v2
  [*] --> NotGranted
  [*] --> Granted: the person named it
  NotGranted --> Asked: request_repository
  NotGranted --> NotGranted: request_repository in a run another agent started (nobody is asked)
  Asked --> Granted: the person says yes
  Asked --> Refused: an explicit no
  Asked --> Asked: any other answer (nothing is recorded, the question can be asked again)
  Granted --> [*]: prepare_workspace and publish_scratch accept it
  Refused --> [*]: request_repository says no more asking, prepare_workspace refuses
```

* **The question is the tool's.** It is written by the tool from the repository's address (no space
  or control character gets into it) and the model's `reason`, which is quoted on one line and cut at 300
  characters. The same tool that `ask_user` is draws it, so a client sees one kind of question: a form of one
  `Choices` question with the options `yes` and `no` on a screen that has the component, the options in the text
  on any other.
* **The model never grants.** What is recorded is the person's **answer to that call**: the result of a
  `request_repository` call that did not fail, or, while the run is parked on it, the message waiting in the inbox
  (`Ctx::peek_inbox`). It is paired with the call by position (providers repeat ids), and it grants the repository
  of **that call's** argument, which is the one the question named. A yes to a question the model wrote with
  `ask_user`, however it is worded, grants nothing; neither does anything a tool printed, and an error
  result of `request_repository` is the tool's own words and counts for nothing, not even as the person naming a
  repository (it may quote an address the model chose).
* **What is a yes, what is a no.** The form's option `yes` (the answer comes back as `- consent: yes`), or, for a question
  that went out as text, the words of the yes option's label (`Yes, add acme/lib`, [above](#access-tiers-what-the-person-lets-it-do-alone)),
  is a **yes**. The form's option `no` (`- consent: no`) is a **no**; words never are. Anything else is **neither** and records
  nothing: `yes`, `y`, `no`, `wait`, `?`, `yes please`, `no, use acme/other` (which does name `acme/other`, as every word of the
  person does). The model still gets the person's words as the call's result, so it can answer them, and the tool asks again;
  only an explicit no closes the question for the task. In a run another agent started nothing is asked
  ([below](#when-another-agent-asks-nobody-to-agree)).
* **Replays are the same.** Before every step the agent reads the answers from the history again and records them
  (`RunNotes::consents`, `Consent { call_id, tool, subject, agreed }`; the same call, tool and subject is not
  recorded twice, and an explicit no is kept): a restarted worker, or another one, reaches the same grants, and a task
  that continues this one reads them from the carried history.
* **Asked until answered.** A repository the person explicitly turned down (`no`) is not asked about again in the
  run: `request_repository` answers that they declined. A message that is neither a yes nor a no does not turn it
  down: the question is asked again.

### A repository of its own, on request

A scratch project needs somewhere to go. When the person has no repository for it and says one may be made, the
model calls `create_repository`. It is the one tool that makes something on the host, so it is the most guarded:

```mermaid
sequenceDiagram
  participant M as the model
  participant T as create_repository
  participant P as the person
  participant A as CoderAgent (before each step)
  participant H as the code host
  participant S as publish_scratch
  M->>T: owner, name, private?, description?
  T->>T: the tier is auto or above? the owner is allowed (the list, else the App's accounts)? the name is valid? the host allows it? it can be made for this owner at all?
  T-->>P: May I create acme/fib on github.com? It will be private and empty. [Create acme/fib] [Don't create it]
  Note over T,P: the run waits (input-required), nothing is created
  P-->>A: yes (the result of the call), recorded for acme/fib:private
  M->>T: the same call again
  T->>H: create the repository, empty (POST /orgs/acme/repos or /user/repos)
  H-->>T: clone_url
  T->>T: the clone URL is allowed? wait until git can reach it (10 s), grant its key, record it
  T-->>M: Created acme/fib (private, empty), repository: <clone url>
  M->>S: publish_scratch(<clone url>)
```

```mermaid
stateDiagram-v2
  [*] --> Refused: the tier is below auto, the feature is off, the owner or the name is not allowed, the host cannot create for the owner
  [*] --> Created: the tier is bypass (no question)
  [*] --> Refused: another agent started the run (nobody to ask)
  [*] --> Asked: no consent for owner/name:visibility yet
  Asked --> Declined: the person says no (asking again is refused)
  Asked --> Asked: any other answer (nothing is recorded)
  Asked --> Consented: the person says yes
  Consented --> Created: create_repository again (empty, granted, recorded)
  Created --> Created: a repeated call is the same result
  Created --> [*]: publish_scratch
```

* **On for a GitHub App, listed for a token.** `CREATE_REPO_OWNERS` names the owners (the chart: `github.createRepoOwners`) and
  restricts to exactly them. Empty, a GitHub App that names its accounts creates for them (`GitCredentials::acts_for`:
  `GITHUB_APP_OWNERS` as a list, or the pinned installation's account; **not `*`**, every account the App is installed on,
  which anyone may add: `GitHubAuth::names_its_accounts`); a token has no
  such list, so with the variable empty the tool refuses every call. An owner that is not allowed is refused with the list.
  The error tells the model to say it cannot create one and to ask the person to make it and name it. It needs the `auto`
  tier, and the tier of a message is the person's word: at `bypass` the yes or no is not asked (the creation is then
  recorded as before), at `auto` it still is.
* **Private and empty.** `private` defaults to true, and a public repository is made only when the model passes
  `private: false` (the prompt reserves it for what the person asked); `auto_init` is false, so the repository has no
  commit, no README and no licence: `publish_scratch` gives it the empty first commit and then the project.
* **Consent is the person's, per repository and per visibility.** The recorded yes (`Consent { call_id, tool, subject }`,
  `subject` being `owner/name:private` or `owner/name:public`) is read from the conversation like the answers to
  `request_repository` ([above](#another-repository-only-with-the-persons-yes)), and a yes to one subject is no yes to another.
  The person naming the repository in their own words does not replace the question.
* **Who it can be made for.** The credentials are the installation's. An organisation uses `POST /orgs/{owner}/repos`.
  The person the credentials are (a token's owner) uses `POST /user/repos` for their own login. Anything else is an
  error result that says why **before the person is asked**: another person's account, and any user at all when the
  credentials are a GitHub App installation (it has no user: `GET /user` is refused, which the host reports as "no
  login"). A token needs the `repo` scope, an App the Administration permission on the organisation; a refusal
  says so to the model.
* **The credentials are asked for the new repository's address** (`https://<first of ALLOWED_REPO_HOSTS>/<owner>/<name>`),
  so the allowed-hosts check and the scoped token apply as for any repository, before anything is sent. The `clone_url`
  the host answers with must pass the workspace's policy too (a host that sends it somewhere else leaves the repository
  made, ungranted, and tells the person to look at it).
* **Replays.** The call is journaled like any tool, and it writes its **intent** (`owner/name`, visibility:
  `RunNotes::creating`) into the run's notes *before* it asks the host. A worker that dies **after** the host created
  the repository and **before** the notes say so runs the call again and finds the name taken **and** its own intent
  there: it looks the repository up (`CodeHost::find_repository`, `GET /repos/{owner}/{name}`), applies the same
  address policy as to a new one, grants it and records it, and the model gets the same answer as the first time. A
  name that is taken **without** an intent is somebody else's and is left alone ("this run did not create it"). The
  intent is removed when the creation is recorded and when the host definitely refused it (a name that exists, a
  validation error, the credentials); a failure that may have happened after the host made it (a timeout) keeps it, so
  that the retry adopts. The intent is not a consent: the person's yes is still read from the conversation.

### When another agent asks: nobody to agree

An agent that another agent's model asked (the orchestration layer's `ask_agent`) has no person behind it, and the asking model
reads the question it would be sent, yes label included. The A2A layer reads who each message was sent for from the claims of its
thread-tools token (`caller`: `main`, or `ask:<n>`), into the run's context `vymalo.caller`, and what the person wrote in the
thread from the `person` member beside the grant, into `vymalo.person`
([`adam-a2a-runtime`](../../crates/adam-a2a-runtime/README.md#a-screen-as-the-sender)). In a run where the context or any
waiting message names an asked agent (`adam_a2a_runtime::asked_by_an_agent`), and for the rest of the run and the tasks that
continue it once one did (`RunNotes::asked_by_an_agent`, so that a later message for the thread's agent does not make the asked
agent's words the person's):

* `request_repository`, `create_repository` and Path B of `merge_pull_request` ask nobody and note no question
  (`consent::ask`): the result is an error that begins `No person is in this conversation` and tells the model to carry on without
  it, or to say in its answer that it needs the person's yes, so that the agent that asked can ask them.
* No words are a consent (`consents_in`); a form's answer still is, because only a screen sends an A2UI action (and the consent
  tools draw no form there).
* What needs nobody's yes is unchanged: `ask_user` asks in words and the asking model answers (the ask goes on), Path A merges,
  and `bypass` asks nothing.
* **The person's words are the ones the orchestrator carries.** Beside the grant of an ask's message, the orchestrator says what
  the person wrote in the thread (`person.said` of the thread-tools metadata: every message of theirs, every job, oldest first, as
  written, a credential redacted, each cut at 4 KiB, the oldest left out beyond 64 KiB), read into the run's context
  `vymalo.person`. In such a run the coder hears **only** those words (`carried_sayings`, from the newest message that carries
  the key): the repositories they name are named (`RunNotes::named_repos`), and the ask's text and the asking model's answers to
  `ask_user` name nothing. Without the member nothing is named, and `request_repository` refuses as above. What the person
  named before the run was asked stays named (the notes only add). The person's form answers are not carried (the
  orchestrator's gap), so a repository named only there is not named here; they can write it in a message.
* **Fail closed:** a message that carries the grant and whose token's claims cannot be read is nobody's too. A message without a
  grant (a plain A2A client) is read as before, and so would be an ask with none; since 2026-10-17 the orchestrator never sends
  an ask to a card that lists `thread-tools/v1` without its grant, it fails the ask instead (vymalo/another-agentic-system#270,
  *verified 2026-10-17* at its commit 591fc28). A child run inherits `vymalo.caller`, which a large context does not drop, and
  not `vymalo.person` (only the protected keys pass to a child), so a child of an asked run names nothing.

The signature of the token is the orchestrator's to check (the agent has no key): what is trusted is the authenticated A2A
caller, as for a form's answer and the access tier. Decision: [ADR 0036](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0036-the-coder-keeps-to-the-access-tier-the-person-picks.md#amended-2026-10-17-an-asked-agent).

### Where the processes of a run run

`run_command`, `run` and `run_checks` do not spawn a process themselves: each asks the run's
**environment** ([`adam_workspace::Environment`](../../crates/adam-workspace/README.md#where-a-runs-processes-run-the-environment-port),
`ToolEnv::environment`) for the run's session, has the session prepare the command from an `ExecSpec`, and spawns what
comes back in a process group of its own. The default is `Local`, this container, and it behaves exactly as the tools always
did (a login shell, the same `cwd`, the same hidden secrets); a deployment composing the coder with another `Environment`
(`ToolEnv::with_environment`, and the same value for `Janitor::with_environment`) runs the processes of a run somewhere
else without the tools changing. `serve` composes `Local` for `RUN_ENVIRONMENT=local` (the default) and
`adam-env-kubernetes`'s `KubeEnvironment` for `kubernetes` ([below](#a-pod-of-its-own-for-each-run)); ADR 0052 removed the
third environment, a repository's devcontainer on a container service.

```mermaid
sequenceDiagram
  participant T as run_command, run, run_checks
  participant E as Environment
  participant S as EnvSession
  participant P as the process
  T->>E: ensure(workspace of the run, progress)
  E-->>T: its steps are shown as steps of the tool call (env:run:step)
  E-->>T: the run's session
  T->>S: prepare(ExecSpec: the program or shell command, cwd, env, hide)
  S-->>T: PreparedCommand
  T->>P: spawn, in a process group of its own
  alt a timeout or a cancel
    T->>P: kill the process group
    T->>S: kill(exec id)
  end
  Note over T,E: the janitor releases the run's environment before it removes the workspace
```

```mermaid
stateDiagram-v2
  [*] --> NoSession: the tool is called
  NoSession --> Session: ensure
  NoSession --> Failed: ensure fails
  Failed --> [*]: the model gets the reason, no check cycle is used, nothing is recorded for the gate
  Session --> Running: prepare, spawn
  Running --> Finished: the process ends
  Running --> Killed: timeout or cancel, the group and the session's kill
  Finished --> [*]
  Killed --> [*]
```

* **Paths are the same everywhere.** The `cwd` of a spec is the slot's own path, so the file tools, `resolve_cwd`
  and the git snapshots of `run_command` need no mapping. The file tools and all git work stay in this process.
* **No secret in a spec.** `ExecSpec.env` carries no value of a secret, and no environment gives a process the model key
  (ADR 0038); what the process must not see of this process's own environment is `ExecSpec.hide`:
  `GITHUB_TOKEN`, `GITHUB_APP_PRIVATE_KEY`, `DATABASE_URL`, `A2A_BEARER_TOKENS` and `MODEL_API_KEY`. The App's key as a *file*
  (`GITHUB_APP_PRIVATE_KEY_PATH`) is a path, not a secret, and the file is readable by the user the checks run as: **in this
  container (no run pods) a command can read the key and mint a token, so no access tier holds
  against a command**; the coder refuses to start that way unless `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` accepts it (and then
  warns at startup), and run pods are what confine it. A name in `hide` stays hidden even when a spec sets it.
* **A failure to make the environment is a result for the model**, worded `the work environment: <reason>` (the end of a
  failed build's output follows, scrubbed): permanent for a configuration or a build that is wrong, transient for a runtime
  that is down or too slow. Nothing ran, no check cycle was used, no `checks` artifact was emitted. A cancel of the run ends
  the wait for `ensure`.
* **A timeout or a cancel** kills the process group here and then calls `EnvSession::kill` with the id of the command, for what
  lives where this process cannot reach. `run_in` (and `run_timed`, which also says how long the process ran, from its spawn until it was stopped, for the sandbox usage) takes the run's `CancelToken`: a cancel ends `run_command`, `run` and
  `run_checks` at once with the `cancelled` tool error (`RunError::Cancelled`), whatever the command was doing (a `sleep 60`
  included), and a command of a run that is cancelled already is not started.

### The work environment: this container, or a run pod of the run's own

ADR 0052 removed the third environment (a repository's devcontainer on a rootless container service), with no
switch and no dormant code. `serve` composes `Local` for `RUN_ENVIRONMENT=local` (the default: on a desktop, the
person's own work sandbox) and `KubeEnvironment` for `kubernetes` ([a pod of its own for each
run](#a-pod-of-its-own-for-each-run)). A repository that brings its own environment names an **image**, which
its run pod runs: `use_repository_environment` ([above](#tools)), offered only with run pods, an allowed image
prefix and a configuration in a writable slot. A configuration that only builds its image or uses Compose is
refused in words: the repository's CI publishes the image.

* **A deployment that asked for the removed path fails closed.** `DEVCONTAINER_RUNTIME=podman` is exit 78 with a
  message naming ADR 0052; every other removed variable (`DEVCONTAINER_*`, `CONTAINER_HOST`) is ignored, and the
  process logs one warning naming it ([the variables](#configuration)).
* **A broken environment is the deployment's.** A run pod that cannot be made is a permanent error result for
  every tool that needs it, and ends with what to do: ask the person with `ask_user`; the deployment fixes the
  template, the image, the quota or the policy, and `use_repository_environment` with `off: true` is the way back
  from a repository's image that cannot start.
* **The `checks` artifact** has `environment {kind: "kubernetes", image}` when the check ran in a run pod (absent
  for this container, so nothing changes for a local deployment); a report of an older coder may say
  `devcontainer` with a `source`, and a consumer that does not know the field ignores it.
* **A missing tool says where it is missing**: in a run pod, the tool has to be in the image the pod
  runs (the deployment's, or the repository's own when the run moved to it).
* **The janitor** releases the environment of a run **before** it removes the run's workspace, and releases what
  `held_runs()` finds for runs that are over (a crash left it).

### A pod of its own for each run

With `RUN_ENVIRONMENT=kubernetes` the commands of a run (`run_command`, `run`, `run_checks`) and everything they start run in **a pod of
the run's own** ([ADR 0019](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0019-a-runs-processes-in-a-pod-of-their-own.md)), made by
[`adam-env-kubernetes`](../../crates/adam-env-kubernetes/README.md)'s `KubeEnvironment`, so that a Rust build, an `npm install` or a Flutter build is
bounded by the pod's memory limit (2Gi in the chart) and an out-of-memory kill takes one run's command and not the coder. The coder pod holds the files,
git and every credential and can be small (about 1Gi). `RUN_ENVIRONMENT` is `local` (this container) unless it says otherwise, so nothing changes for a deployment that
does not opt in.

* **Where the pod comes from.** `RUN_POD_TEMPLATE_FILE`, a Pod the chart mounts: the image (the `workspace` image, by tag and digest), the resources,
  the priority class, the security context, the volumes, `MODEL_API_KEY` from the deployment's Secret and the node affinity are the deployment's; the
  coder only adds a name (`adam-run-<hash of the run id>`), the namespace, labels and annotations. The file is read and checked at startup (a template
  the cluster's admission policy would refuse, without the container the commands run in, or in which that container does not mount a volume at `WORKSPACE_ROOT`
  once and whole, is exit 78). The pod mounts only what its run needs of the coder's workspace volume, at the **same paths**, so a path means the same in both and
  the pod sees no other run ([ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md)): the run's directory, **each slot's directory on its
  own** (a mount point: the pod cannot rename, move, remove or exchange it, which is what lets the coder's `git`, that finds its work tree by name, rely on the
  name), and for each worktree its mirror **read-only** and the worktree's own directory in it. Git in the pod reads; whatever writes the mirror (`git commit`,
  `add`, `tag`, `config --local`) fails, and the coder's tools commit. A slot added to the run later makes the pod again when no command runs in it, and otherwise the
  next command waits for the command like it waits for a slot. **The file and git tools never ask for the pod**, so `prepare_workspace`, `start_scratch`,
  `publish_scratch` and the take-over of a conversation's scratch projects call `Environment::seal` right after the slot is there: a stale pod that is idle is deleted at
  once and the next command makes the new one. While a command runs in the pod the slot stays and the result of the tool that added it says so (the seal is
  repeated by the next `ensure`); a failed seal never undoes a slot.
* **A command** is the program `adam-kube-exec` (in the image: `RUN_POD_EXEC_BINARY`), which the tools spawn as any command, in a process group of its
  own, with an empty environment but the variables it needs to reach the cluster. It runs `adam-exec run|shell` in the pod over `pods/exec` and exits
  with the command's code. A timeout or a cancel kills the client **and** runs `adam-exec kill` in the pod. **No GitHub credential, `DATABASE_URL` or
  bearer token is ever in a run pod**, and no model key either: the template names no Secret, and the admission policy allows none.
* **First command, and idle pods.** The pod is made on the first command of a run and waited for (`RUN_POD_READY_TIMEOUT_SECS`), with a step
  (`env:<run>:run-pod`). A pod no command used for `RUN_POD_IDLE_SECS` and that runs nothing is deleted, and the next command makes another: a run that
  waits hours for a person holds no pod. The janitor deletes the pod of a run that is over before it removes the workspace, and sweeps the pods it finds
  by label (`held_runs`) after a crash.
* **A slot is waited for.** A pod the namespace's quota refuses (HTTP 403 `exceeded quota`), a cluster that does not answer and a pod no node has
  room for are `EnvError::Unavailable`. Where this environment is on, the tool does **not** fail at once and does **not** run in this container instead:
  it tries again after 2, 4, 8, ... up to 30 seconds, for `RUN_POD_WAIT_SECS`, with a step `env:<run>:slot` ("Waiting for a slot for the run's
  environment", with the reason and what is left) that ends completed or failed, and a cancel of the run ends the wait (`ToolEnv::with_unavailable_wait`).
  After the wait the tool's result is the transient error. Without the setting the first `Unavailable` is the result
  at once (a local deployment's behaviour).
* **Its time is usage.** The template's run container requests (`resources.requests.cpu` and `memory`) are the pod's shape, read at
  startup (a request that is not a Kubernetes quantity is exit 78), and `EnvSession::sandbox_shape()` of the pod's session says it: the
  coder weights each command's time by it in the task's `sandbox` usage (see *Tokens*).
* **The tools** are `adam-exec` alone, copied by the pod's init container into `/opt/adam/bin`: no agent binary (ADR 0038). `EnvKind::Kubernetes` is what the `checks` artifact's `environment` says
  (`kind: "kubernetes"`, the image).
* **The repository's own `devcontainer.json` is not read** to make the pod: the template's image is the environment,
  and a tool that image lacks is reported to the person like any missing tool. `use_repository_environment` moves the
  pod to an image the repository names (ADR 0052).

### Looking around, and what it may not do

`run_command` is the only tool that runs a model's command outside the check gate, so changes it makes
to `HEAD`, the branch and the working tree are undone: the worktree is recorded, the command runs, and the
worktree is compared with what was recorded. The record also covers what a command could change without
touching a file and that later git calls of the coder would act on: the refs outside the agent's own
namespaces (`refs/heads/agent/*` and `refs/remotes/*` are other runs' and fetches', and move while a
command runs) and the local git configuration (without `branch.*`, which `prepare` writes), so a
`core.fsmonitor`, a `remote.origin.pushurl`, a `url.*.insteadOf`, an alias, a new branch or tag is undone too.
**This is a guard against accidents, not isolation**, and not what the credentials rely on (the workspace
puts the mirror's configuration back to what it writes itself, under its lock, before every credentialed command: a key the workspace did not write is removed, the remote's two keys are reset, and the command then runs). A command can
still read everything the process can, use the network and write outside the worktree. The refs and the
configuration are shared by every run on the mirror and other runs change them while a command runs, so
these are **not** compared, and a command can change them unseen: `refs/heads/agent/*` (another run's
branch), `refs/remotes/*`, `refs/tags/*` (a fetch follows tags) and `refs/stash` (a `git stash` elsewhere),
and the configuration keys `branch.agent/*.adam-run`, `.remote` and `.merge`. `info/exclude` is compared (read as a regular file, and put back by replacing it:
a link or a pipe at it, or a link at `.git/info`, makes the state unknown and nothing is run).
**The branch a worktree is put back on is the run's own, from the metadata (`Worktree::local_branch`), never what `HEAD` names** (`HEAD` is a file the run's commands can write
unless the pod mounts it read-only): when `HEAD` is not on that branch before the command, `run_command` and `run` run nothing and say why, and a restore from such a
record writes nothing, so no other run's branch is reset. `HEAD` is written back only when it differs.
The restore holds the mirror lock, refuses to touch anything if the worktree's `.git` no longer points at this
run's git directory (and puts that file back first, written beside it and renamed over it **in the directory the coder opened as the slot**, so that a link a command put there is replaced and never written through, and a slot swapped for a link meanwhile is not followed), and deletes and sets refs with `--no-deref`. **Every `git` the coder
runs on a slot here is pinned to the repository the coder's own metadata names** (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`:
`GitAt` in `tools/gitcli.rs`, `adam_workspace::GitPin`), so the `.git` file and the `commondir` and `gitdir` of the worktree's
directory in the mirror, which a command can rewrite, steer nothing ([ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md)); a
worktree whose git directory the metadata cannot tell, or whose `commondir` is not what git wrote, is refused (every question about it is "unknown"). The copy of the index the tree id is computed in is made outside the volume
(`adam_workspace::safe_fs`), so no name in the run's directory can be a link to somewhere else. Where the tree cannot be computed (an embedded repository without a commit), the record falls back to
`git status`: a change is still seen and refused, but only `HEAD` and the branch are put back, and the model
is told the files may differ.

```mermaid
sequenceDiagram
  participant M as Model
  participant T as run_command
  participant W as Worktree
  participant S as Shell (bash -lc)
  M->>T: command
  T->>W: record HEAD, branch and tree of the files
  T->>S: run (timeout, output cap, no secrets)
  S-->>T: exit code and output tail
  T->>W: read HEAD, branch and tree again
  alt nothing differs
    alt the shell could not find a command
      T-->>M: the workspace lacks it: no cycle, no checks
    else it ran
      T-->>M: exit code and output, no artifact, no cycle
    end
  else something differs
    T->>W: reset --hard, clean, read-tree: back to the record
    T-->>M: refused and undone, changes go through the file tools
  end
```

```mermaid
stateDiagram-v2
  [*] --> Recorded: HEAD, branch, tree
  Recorded --> Ran: the command
  Ran --> Unchanged: same HEAD, branch and tree
  Ran --> Changed: any of them differs
  Changed --> Undone: restored to the record
  Unchanged --> MissingTool: the shell could not find a command
  Unchanged --> Answered: exit code and output
  Undone --> [*]: refused
  MissingTool --> [*]: reported, nothing counted
  Answered --> [*]
```

### Commands that keep running: `start_command`, `stop_command`, `list_commands`

[ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md) decision 13.
`bin/adam-coder/src/tools/background.rs`; the diagrams are in [The coder agent](../../docs/reference/coder-agent.md#commands-that-keep-running).

* **The id is the call's output id** (`adam_llm_agent::output_id_of`), so a start step that runs again has the same id, and the
  output is read with `read_output`, whose schema did not change. The output is appended to `<root>/outputs/<run>/<id>.txt` as it
  arrives, scrubbed **before** it is written (`StreamScrubber`: no secret, split or not, is ever on the volume) and folded into lines
  (`LineFolder`: only complete lines are written, so a page of lines already there is the same bytes on every read; a page of a live
  file never shows or counts the bytes after its last newline). `FileKept` knows the id is live (`open_live`, `end_live`, `is_live`),
  and the last line of the last page is `[running: N lines so far; next page: offset=N+1]`. The file stops at 16 MiB
  (`CoderSettings::background_output_max`) or when the run has no room (64 MiB, `CoderSettings::run_kept_max`, `FileKept::with_run_max`;
  a start with less than 1 MiB left is refused before anything is spawned); then only the last 64 KiB stay in memory, for
  `stop_command` and `list_commands`. What the process writes to stderr is kept with its stdout.
* **The record** `<id>.cmd` (JSON, `0600`): the command (scrubbed, 1 KiB), slot, cwd, exec id, **owner** (a token this process made at
  start), the pid and its start time, **`beat`** (unix seconds), **`stop_requested`**, `state` (`starting`, `running`, `exited`,
  `stopped`, `gone`).
* **Several workers.** A run moves between workers at every step, so a record this process does not hold is usually another
  worker's live command. The owner writes the beat at start and at every sweep (`BACKGROUND_SWEEP_SECS`); a record is **stale** when
  its beat is older than `stale_after(sweep)`: the larger of three sweeps and 60 s (`BEAT_STALE_FLOOR_SECS`; the clocks of the workers
  are assumed to agree within that). A fresh record is listed as running, counts against `BACKGROUND_COMMANDS_MAX`, is read through
  its file, is left alone by a start of another id, and is stopped by a **stop request** in its record (and, in a pod or a
  run pod, by the kill of its exec id): its owner's sweep stops it, so `stop_command` returns how it ended, or says the stop
  was asked and the owner does it within a sweep. A stale one is a dead worker's: its process (by exec id, by pid with its start time,
  and what is left of its group) is killed and the record says `gone: the worker that ran it is gone; start it again`. The janitor
  settles the records of a run that is over before it removes `outputs/<run>` with the workspace.
* **Replay.** The registry (`Commands`, `ToolEnv::commands`) finds the command of the id, or its record is fresh (another worker
  runs it), or it ended: the call returns its view and starts nothing. A stale record is an earlier try that died: its process is
  killed and the command starts again, its output begun again. At most one process per id.
* **When it stops:** `stop_command`; `BACKGROUND_COMMAND_MAX_SECS`; the root run ends or any run of the tree parks on the person
  (`ask_user`) or on the model until it is woken (a refusal of `over_limit`, ADR 0067; `CoderAgent::step`: at once on the worker
  that holds the command, a stop request in the record of one another worker holds, carried
  out within one sweep; the end of a child run stops nothing, nor does a park on a subagent or a timer); a cancel never calls the
  agent, so `Commands::sweep` reads the run's standing every `BACKGROUND_SWEEP_SECS` and stops what is over; `use_repository_environment`;
  the janitor's release; the worker's shutdown (`gone: the worker stopped...`; `CommandsSweep` is the component, `wire_commands`
  gives the tools, the janitor and the sweep one registry). A process group is killed whatever ended the leader, and what a pod or a
  run pod holds is stopped by exec id (`CoderSettings::background_kill_wait` bounds the call). A command in a pod
  that a signal ended and nobody asked for says its environment was probably made again.
* **Limits:** at most `BACKGROUND_COMMANDS_MAX` run at once in a run, on every worker (refused with the number and how to stop one).
  Commands belong to the **root run**: a subagent's tools reach them, and the read-only helpers cannot start one (tier `plan`). Time
  limits of the tools: see `own_limit`.
* **Git.** The slot's git state is read at the start and at the end. A changed configuration (`core.hooksPath`, `core.fsmonitor`, a
  filter, a URL, `info/exclude`) is put back, as `run` does. A changed HEAD, ref or `.git` is **reported and not undone**, because the
  run's own `commit_and_push` moves them too. Nothing is said when the state cannot be read at the end. `run_command` and `run` name the
  commands that keep running in their slot in every refusal.
* **Sandbox time (ADR 0043)** is reported once, at the call that sees the end; a command stopped by the sweep or the run's end goes unmetered.
* The prompt names the three tools in one line (the guidance is in the tool descriptions, which are fixed for the process).

### Language servers: `file_diagnostics`, `find_definition`, `find_references`

[ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md) slice 17.
`bin/adam-coder/src/tools/lsp/`; the diagrams, the limits and the stop points are in
[The coder agent](../../docs/reference/coder-agent.md#language-servers) (this section does not copy them).

* **`mod.rs`** the three tools and what a call does (probe, server, sync, wait, request, format); **`server.rs`** `Servers` (held by
  `Commands`), `Server`, the supervisor of a process, `Shared` (what the server's messages change: progress, status, published
  diagnostics) and `Gate` (one call at a time, the sync of what is on the disk); **`rpc.rs`** the JSON-RPC client over `Content-Length`
  frames (`Client`, `Peer`, `RpcError` with a class, `read_frame` and its bounds: 16 MiB a message, 32 header lines of 1 KiB); **`position.rs`**
  columns in UTF-8, UTF-16 or characters, finding the symbol on its line, `file://` addresses; **`table.rs`** the closed `Language` and the
  `ServerTable` (`ToolEnv::language_table`), with the settings each server is started with.
* **Eleven languages** (the table and the markers are [in the reference](../../docs/reference/coder-agent.md#language-servers)): Rust,
  TypeScript and JavaScript, Python, Go, Dart, and the six of [ADR 0091](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0091-the-coder-knows-six-more-languages-the-files-every-repository-has.md):
  TOML (`taplo`), YAML, JSON, shell, Dockerfile and C and C++ (`clangd --background-index=false`). A file is matched by its name
  (`Dockerfile`, `Containerfile`) and then by its extension. The YAML, JSON and TOML servers fetch no schema on their own, in either mode.
  The workspace image does not have the six yet (ADR 0091 LS2): a call on such a file says the server is not on `PATH`.
* **A server is a process the coder holds**: `ExecSpec::background` through `EnvSession::prepare`, `stdin` and `stdout` piped, a process
  group of its own; killed by group, by the environment's `kill` of the exec id and by what the group left, at every stop point of a command that keeps
  running (`Commands::stop_run`, `sweep`, `stop_all`; a dropped registry), and when it is idle, for room, or when its environment is not the one it
  started in.
* **It never writes, at the boundaries of a call.** `workspace/applyEdit` is answered `applied: false`. A server has a **mode** (`Mode`, part of its
  key): **safe** in a reference and at tier `plan` (the reference settings, and the slot's state compared after each call: a reference against its
  state when the server started, a writable slot against its state before the call; a difference is put back and the server stopped), **full** in a
  writable slot at a tier that may write (as `run_checks` there). What that covers and what it does not is
  [in the reference](../../docs/reference/coder-agent.md#language-servers): git-visible state of the call's slot, at call boundaries; project code still runs.
* **One writer, whole frames.** `rpc.rs` has a task that writes, fed by a queue: a message is written whole whatever happens to the call that queued it.
  A server that is starting counts toward `LANGUAGE_SERVERS_MAX`, and the bound is one decision at a time.
* **The scripted server** `src/bin/adam-lsp-script.rs` (`tests/language_servers.rs`) is a second binary of the crate, not built into any image
  (`log_argv` logs the arguments its launch line gave it, so a test runs the production launch lines on it); the
  gated `tests/real_language_servers.rs` runs the real servers (`ADAM_TEST_LANGUAGE_SERVERS=1`; the `image` job of `.github/workflows/coder.yml`
  runs it in the built image, where the workspace base has them, and `IN_THE_IMAGE` names the servers it may not skip: not yet the six of ADR 0091).
* **Settings:** `LANGUAGE_SERVERS`, `LANGUAGE_SERVER_IDLE_SECS`, `LANGUAGE_SERVERS_MAX` ([Configuration](#configuration)).

### Making something with a command

`run` is `run_command`'s sibling for the jobs that need a command to **make** something: generate or export a file, install
dependencies, build. Before it the only command that could keep its changes was `run_checks`, so the coder in the owner's
chat of 2026-10-02 ran `npm run render` as a check, and the job's gate recorded it as one the project's code passed. Three
tools now share the shell, one job each:

| Tool | For | Changes to the files | A check? |
|---|---|---|---|
| `run_command` | looking around | undone, and refused | no |
| `run` | making a file or changing the worktree with a command | **kept** | **no** |
| `run_checks` | the project's own checks | kept | yes: a cycle, a `checks` artifact, the gate |

`run` takes the same record of the worktree as `run_command` (the git directory, the `.git` file, `HEAD`, the branch, the refs
outside the namespaces other runs move, the local configuration, `info/exclude`), and after the command compares **all of
it except the files**. A command that left git as it found it keeps its files; one that did not (a commit, a branch, a `git
config`, a rewritten `.git` file) is undone **entirely**, its files included, and refused: what it made on the way cannot be
told from what it broke, and restoring `HEAD` under files that belong to another commit would leave a state nobody chose.
The index is not compared (`git add` is harmless: `commit_and_push` adds everything). The same caveats as for `run_command`
hold: a guard against accidents, not isolation.

```mermaid
sequenceDiagram
  participant M as Model
  participant T as run
  participant W as Worktree
  participant S as Shell (bash -lc)
  M->>T: command
  T->>W: record git (HEAD, branch, refs, configuration, .git) and the tree
  T->>S: run (timeout, output cap, no secrets)
  S-->>T: exit code and output tail
  T->>W: read the record again
  alt git is as it was
    alt the shell could not find a command
      T-->>M: the workspace lacks it: no cycle, no checks
    else it ran
      T-->>M: exit code, output and the files that changed, no artifact, no cycle, no check record in the notes
    end
  else git differs
    T->>W: reset --hard, clean, read-tree: back to the record, files too
    T-->>M: refused and undone, commit with commit_and_push
  end
```

```mermaid
stateDiagram-v2
  [*] --> Recorded: git and the tree
  Recorded --> Ran: the command
  Ran --> GitAsItWas: same git directory, HEAD, branch, refs, configuration
  Ran --> GitChanged: any of them differs
  GitChanged --> Undone: restored to the record, files included
  GitAsItWas --> MissingTool: the shell could not find a command
  GitAsItWas --> Kept: exit code, output, the files that changed
  Undone --> [*]: refused
  MissingTool --> [*]: reported, nothing counted
  Kept --> [*]
```

The gate does not change. A check that passed is for the tree it ran on (`RunNotes::checked`), `run` changes the tree and
records nothing, so the pull request is allowed only after `run_checks` has run on the new tree, exactly as after `write_file`. A file a command made is shared with `share_file`, which reads the workspace's one directory whatever
ran in it. A screenshot of a web page is one: the prompt names `obscura`, the headless browser of the coder's image and of
the default environment, with `--allow-private-network` for a page served on 127.0.0.1, and says to delete the picture
before committing. It names it as part of the environment, for any page, and forbids installing Chromium, Playwright or
another browser: a check that needs one is a missing toolchain (a live run installed both although obscura was there).

### A task that continues a task

A rework or a follow-up is a new A2A task in the same `contextId` that names the task it builds on in
`referenceTaskIds`. `CoderStarter` and `CoderAgent` forward `init_continuing` to `LlmStarter`, so the new
run starts from the conversation of the referenced run (see
[ADR 0003](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0003-a-new-task-continues-the-task-it-references.md)). Three things follow:

* **The person's words are all of the conversation's.** `person_sayings` reads the user messages of the
  whole carried conversation, so a repository named in the first task is named in the second. A continued
  user message can have several text parts (the task, the marker that says older turns were left out, the
  next message), so they are read **part by part**, skipping the marker (`Conversation::is_omission_marker`,
  which only ever matches the framework's own text, never a message that merely starts like it) and never
  letting a block one part leaves open swallow the next. Everything else is as above: assistant text and
  tool results never name a repository, nor does text in an `untrusted` fence.
* **The branch can be carried on.** `prepare_workspace`'s `branch` starts the worktree from the branch an
  earlier task pushed, and `open_pull_request` later moves that branch to the run's commits (after its
  gate) and reports the pull request that is already open for it ("was already open") instead of failing or
  opening another. The branch is **not taken on the model's word**, and **not parsed out of text** when it
  can be avoided: `commit_and_push` records the line of work itself in the notes of its run
  (`RunNotes::pushed_branches`: the branch it continued, or the run's own), and before every step the agent
  adds the `pushed_branches` of the notes of the run it continues (`Conversation::continued_from`; it holds
  what that run inherited too, so one hop is enough). Only when those notes are not there (the earlier run's
  volume is not this worker's, as with the `isolated` placement) does it read the `commit_and_push` results
  of the carried history, paired with their call by position, and then only results that end in the two
  lines `repository: <url>` and `branch: <name>` and that history truncation did not cut (the cut is exactly
  where the lines are, so a shortened result is no evidence). The tool accepts only a branch recorded for the
  repository it is asked about; a name the model found in the repository (another person's branch, say) is
  refused and the model is told to start a new branch. The workspace adds its own limits
  (`Workspaces::prepare_continuing`): an `agent/*` branch that exists on the remote, never forced. The
  worktree is still the run's own (`agent/<run>` is what is checked out and what `commit_and_push` pushes);
  `Worktree::branch` names the continued branch, `Worktree::local_branch` the run's own.
* **A new job stays a new job.** Without `branch` the worktree starts from the base branch on a branch of
  its own, as before, and the prompt says when to use which.

```mermaid
sequenceDiagram
  autonumber
  participant M as Model
  participant T as Coder tools
  participant W as Worktree (agent/run2)
  participant R as Remote
  participant H as Code host (PR 7 on agent/abc)
  M->>T: prepare_workspace(branch agent/abc)
  T->>W: start from origin/agent/abc
  M->>T: run_checks, commit_and_push
  T->>R: push agent/run2 (agent/abc untouched)
  M->>T: open_pull_request
  alt gate passed, or red checks accepted
    T->>R: push run2:agent/abc (fast-forward, never forced)
    T->>H: find the pull request of agent/abc (head and base)
    H-->>T: PR 7
    opt red checks accepted
      T->>H: comment: the update was not verified
    end
    T-->>M: PR 7 was already open and carries the commits
  else red or unchecked, or budget spent
    T-->>M: refused: nothing touched agent/abc or PR 7
  else agent/abc moved on the remote
    T-->>M: refused, ask the person (commits are on agent/run2)
  end
```

```mermaid
stateDiagram-v2
  [*] --> Prepared: prepare_workspace(branch)
  Prepared --> PushedOwn: commit_and_push (agent/run2)
  PushedOwn --> PushedOwn: more work, commit_and_push
  PushedOwn --> Gated: open_pull_request
  Gated --> Refused: checks red or missing, unless accepted
  Refused --> PushedOwn: fix, re-run the checks
  Gated --> Moved: agent/abc fast-forwarded to the pushed commit
  Gated --> Stale: agent/abc moved on the remote
  Stale --> [*]: ask the person; nothing overwritten
  Moved --> Reported: the open pull request is reported
  Reported --> [*]: completed
  Refused --> [*]: check budget spent, the run fails: the pull request was not updated
```

The old run's workspace is not removed by this task: the janitor removes it when that run is over ([below](#the-workspace-of-a-run)); the branch
that was pushed is what carries the work, so the new worktree does not depend on it.

### Who it is

The coder has a name and talks like a colleague, not like its tool schemas (adam-rs#55).

* **Its name** is `Adam` (the crate and the binary stay `adam-coder`): `vars.display_name` in `agent/instructions.md`, said by the first line of the prompt,
  `Your name is {{display_name}}.`, and the `card.name` the A2A card advertises. "What is your name?" is answered
  with it, never with "I don't have a name". A deployment that mounts its own folder
  ([`ADAM_AGENT_DIR`](#a-folder-at-run-time-adam_agent_dir)) changes the name by changing the var (and `card.name`).
* **What the person sees** (the section of the same name in the prompt): the words written before a tool call are
  working notes, shown in the activity panel beside the steps and not as part of the conversation, one line each; the reply
  that ends the turn is the only text of the coder's in the conversation, so it is complete on its own (never "as I said
  above") and puts the result first; and replies render as Markdown (headings, bold, lists, tables, links, code
  blocks), so the coder uses them when they help and not for a one-line answer. **When it has a `turn_output` tool** (the
  thread tool of an orchestration layer that lists it, [ADR 0014](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0014-a-turn-output-answer-is-the-runs-answer.md))
  it gives that answer by calling the tool with the whole answer once everything else is done and writes nothing after it (the
  call ends the turn: no closing line, no copy of the answer);
  the instructions read the same without the tool (the reply that ends the turn is the answer) and when the call fails.
  `show` and `ui_catalog` are as
  [`adam-ui`](../../crates/adam-ui/README.md) makes them (`show` refuses a `Choices` form: ask with `ask_user`).
* **A greeting gets a greeting**: "hi" is answered with a short greeting that says the name and what the agent does
  in one sentence (the second persona line, `In one sentence: <summary>.`) and asks one open question, what it can help with. It is not a task with something missing, so no tool is called
  and nothing is asked for "the task" or for a repository. The run waits for the answer (A2A `input-required`, as for any plain-text reply that asks).
* **"What can you do?" and "list your tools"** are answered in plain words first: answer and explain, research when it has research tools, write a report, plan or chart
  and share it as a file, plan a large request and confirm it, make a change to a repository the person names (look around,
  run its checks, push a branch, open a pull request), ask when unsure. Then what
  it cannot do, and why: it works only on a repository the person names (it cannot start without one or create one),
  and it makes the change inside a private worktree of the repository, itself (`read_file`, `write_file`,
  `apply_patch`: adam-rs#53) Tool names and arguments appear only if the person asks for the
  detail. The "what I can't do" sentence stays true until the scratch workspace and repository creation of
  adam-rs#52 and #54 land, and then it must change with them.
* **The two persona lines are a convention**: the body of the instructions starts with exactly
  `Your name is {{display_name}}.` and then `In one sentence: <summary>.` (the summary ends at its first period and has
  no `"` or `\`). The mocks of the model build their greeting from those two lines (`mock-coder` in
  `dev/wiremock/mock-openai`), so editing them changes the mocked answer, and a folder for another agent that follows
  the convention gets a greeting from the same mock.

Which words a live model chooses is *unverified*. What is tested: the model is sent the persona lines, the rules
above and the rest of the prompt (the instruction snapshot, `tests/fixtures/agent/prompt.txt`), a scripted model that
greets from the persona lines gets the run to wait without any tool, editing the folder changes the greeting
(`tests/agent_files.rs`), and the whole chain runs through the compose stack (`dev/greeting-e2e.sh`).

### Where the prompt and the card live

One file, [`agent/instructions.md`](agent/instructions.md), holds what describes the agent, in the format of
[`docs/reference/agent-files.md`](../../docs/reference/agent-files.md): the frontmatter has `name` (`coder`, which must equal
`AGENT_NAME`), `description`, `limits` (200 turns, 400 tool calls, 200000 tokens of history, the `LlmAgent` default stated in the folder, ADR 0088; no output cap, so the
model's profile or the 128,000 fallback applies, ADR 0064),
`vars.max_check_cycles` (the default, 3), `vars.scratch_check_cycles` (5), `vars.display_name` (`Adam`: the name the agent says), `vars.repository_creation` (what the prompt says about making a repository for the person: the default is the sentence for a deployment that allows it, and **when `CREATE_REPO_OWNERS` is empty `CoderAgent` replaces it with a note that there is no such tool**, that the person must create the repository and name it, and that "a new repository" is never an option of a question; a folder that does not declare the var keeps its own text) and `card:` (the A2A
card: name `Adam`, the skills `explain`, `research`, `documents` and `coding-task`, each with tags and examples); the body is the system prompt.

```mermaid
sequenceDiagram
  participant B as build.rs
  participant C as adam-coder (lib)
  participant D as AgentDef
  participant A as CoderAgent
  B->>C: adam_agent_fs::build("agent").emit(): validates the file, writes OUT_DIR/adam_agent.rs
  C->>D: from_manifest(AGENT) (adam::include_agent!)
  A->>D: var("max_check_cycles", settings), bind(coder_tools), state(ToolEnv), model(client, alias)
  D-->>A: Assembly: the root LlmAgent, its prompt, limits, tools
  Note over A: the LlmAgent steps the run, CoderAgent adds the completion policy
  C->>D: card(public_url, CARGO_PKG_VERSION) for the A2A router
```

To change what the model is told or what the card advertises, edit that file and run the tests: the
build fails with the file and line if the frontmatter is wrong, and binding fails at startup (not in the
middle of a run) for a `{{placeholder}}` the frontmatter does not declare, a var it declares and the body never
uses, or a `tools:` name the coder does not register. Then update `tests/fixtures/agent/prompt.txt` (the
**instruction snapshot**: the body of `instructions.md`, placeholders as written) and `card.json` in the same commit:
a change of what the model is told is a reviewed diff of those files, a change of behaviour to decide on and not
a refactor (see [Tests](#tests)). The rendered body is under the loader's 30,000 characters by about 250 (the count
varies a few characters with the check limits): a sentence added needs an equal length cut, and
`the_prompt_names_no_opencode_and_stays_under_30000_chars` says when it does not. The limit in the prompt follows
`MAX_CHECK_CYCLES` and `SCRATCH_CHECK_CYCLES`: the process passes `CoderSettings::max_check_cycles` and
`scratch_check_cycles` as the vars, so the file's defaults only apply to a caller that does not.

What stays in Rust is what a file cannot say: the tools, the completion policy (`CoderAgent`
wraps the assembled `LlmAgent`, fails a run that ends on red checks with no cycles left and no pull request and turns any
other stop without one into a question), the record of the repositories the person named, and the
redaction. `CoderAgent::new` and `with_tools` panic if the agent cannot be assembled, which only a model alias that
is empty or has whitespace can cause; `try_new` and `try_with_tools` return the error, and the binary uses those,
so a bad `MODEL` is a startup error. A control plane has no model, so it takes the card from the file with
`AgentDef::card` (`agent_card(url)`), and `CoderAgent::assembly().card(url, version)` gives the same card.

The Docker build context must contain `agent/`: `docker/coder/Dockerfile.dockerignore` excludes `**/*.md` and
re-includes `bin/adam-coder/agent/**`, and `build.rs` fails the build without the file.

#### A folder at run time (`ADAM_AGENT_DIR`)

The same files can be read when the process starts instead of when it was built
([ADR 0004](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0004-agent-folders-at-run-time.md)). Set `ADAM_AGENT_DIR` to the directory that holds
`agent/` (or to `agent/` itself) and **every role** reads it once, at startup: the control plane serves the card
of the folder, the workers assemble the agent from its prompt, limits, vars, skills and subagents. Unset or blank,
the copy `build.rs` embedded is used, as before. There is no watcher: an edit applies at the next start
(`docker compose --profile app up -d coder`, a rollout), so a restart is a deploy, and a change to which tools exist
(`tools:`, a subagent) can fail the replay of a run that is mid-turn, like any deploy of new code.

```mermaid
sequenceDiagram
  participant S as serve
  participant F as AgentFiles
  participant A as AgentFolder (adam-assembly)
  participant C as CoderAgent
  S->>F: AgentFiles::load(ADAM_AGENT_DIR)
  alt unset or blank
    F-->>S: Embedded
  else a folder
    F->>A: AgentFolder::load(path)
    A-->>F: def, warnings, digest (or the diagnostics)
    F->>F: name must be `coder`
    F-->>S: Folder
  end
  S->>S: log `agent files` (source, path, digest, agent, warnings) and each warning
  S->>C: CoderAgent::try_from_files(files, ...) (workers), agent_card_from(files, url) (control plane)
```

The contract of a folder:

| The folder | Rule |
|---|---|
| `name` | must be `coder` (`AGENT_NAME`): the runs are stored under it. Another name exits 78 naming the field |
| `vars` | must declare `max_check_cycles`: the process supplies the value (`MAX_CHECK_CYCLES`), and a folder without the var fails at assembly naming it. `scratch_check_cycles` (`SCRATCH_CHECK_CYCLES`) is optional: a folder that declares it (the shipped one does) must use it in its prompt, and one that does not keeps working, the tools enforcing the limit and saying it when it is reached. Declare `display_name` too if the prompt uses `{{display_name}}` (the shipped one does); the file's value is the name the agent says |
| `description` or `card.description` | one of them: the card needs it (exit 78 for a control plane otherwise) |
| `tools:` | optional; may narrow the coder's own tools, and a name that is not one is refused with a suggestion. Without it the agent gets all of them |
| `subagents/` | assembled and **registered beside the coder** (`coder/<name>`, `CoderAgent::subagents`). A subagent runs as a child run with its own run id, so the tools that work on the worktree of the run that calls them find none in it: give it tools that need no worktree |
| `mcp.json` | optional: the MCP servers whose tools the agent gets, named `<server>__<tool>` after its own (see [MCP tools](#mcp-tools-from-the-folder)). Connected by the **workers** at startup |
| `schedules/` | run ([ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)), as in `adam-agent`: the worker roles register the coder's scheduler (`coder/adam.schedule`), and a `schedules` worker component (`adam_schedule::reconcile_until_stopped`) reconciles the scheduler runs with the files at start; a firing is a run of the coder with the prompt as a person's message, so the repositories it names are granted as a person's would be. **Nobody answers a firing**: its conversation (`adam.schedule:coder/<name>@<due>`) is no A2A caller's, so a firing never waits for a person. `ask_user` and `request_repository` answer the model that nothing can be asked (`adam_llm_agent::UNATTENDED`) and it goes on; a firing that would end with a question, or with work it owes (not committed, not pushed, no pull request), ends `Failed`, naming why and quoting the end of its answer. A firing's subagents know it too (the firing's context carries `adam.unattended`, which children inherit). Write a schedule's prompt so that it need not ask. **With `WORKSPACE_PLACEMENT` `affinity` or `isolated`**, which pin a run to the worker that first claimed it (`ClaimScope::Pinned`), a scheduler run is pinned too: its firings wait for that worker's free slots (a delay counted in `missed`), and when that worker is gone for good it never fires again, restarts included, since `reconcile` keeps an open scheduler of the same spec and a pin is never cleared; only a change to the schedule (a new hash) or cancelling that run starts a new one. Both are known gaps (ADR 0060) |
| the rest | skills, `limits`, `model:` and the card follow the [agent files](../../docs/reference/agent-files.md) |

What a folder cannot change is what the tools do (the policy, the checks, the redaction): it changes what the agent
says and offers. Any mistake in the files (not found, a YAML error, an unknown tool, another agent's name, several
agents under `agents/`) stops the process before it connects, exit code 78, with every finding as
`path:line: error: ...` in the one `adam-coder failed` line. A warning does not stop it and is logged as
`path:line: warning: ...`. The `agent files` line says what runs: `source` (`folder` or `embedded`), `path` (the directory that holds `agent/`:
`/etc/adam` for `ADAM_AGENT_DIR=/etc/adam/agent`), `digest`
(`sha256:...`; the shipped `agent/` read from disk has the digest of the embedded copy), `agent` and `warnings`. The
folder must be readable by the runtime user (uid 10001 in the image).

#### MCP tools from the folder

An `agent/mcp.json` in the folder (and one next to each subagent's file) names MCP servers; every worker
connects them once at startup, before it serves, and gives the agent their tools beside its own, named
`<server>__<tool>` (`tools:` in the frontmatter selects among all of them: `linear__*` takes a server's tools).
Servers are streamable HTTP (`type: http`) or local processes (`command`); `type: sse` is refused. The format and the
rules are those of [`adam-mcp`](../../crates/adam-mcp/README.md) and
[MCP tools at run time](../../docs/reference/agent-files.md#mcp-tools-at-run-time-feature-mcp).

```json
{
  "mcpServers": {
    "search": {
      "type": "http",
      "url": "https://search.example.com/mcp",
      "headers": { "Authorization": "Bearer ${SEARCH_TOKEN}" },
      "tools": ["web_search"]
    }
  }
}
```

* **`${VAR}` and `${VAR:-default}`** in `headers`, `args` and `env` read the process environment (`SEARCH_TOKEN`
  above): put credentials there. A variable that is unset (and has no default) stops the process with exit 78
  naming the variable, never its value.
* **`${VAR}` in a `url`** is refused (exit 78 naming the variable) unless the deployment sets
  `MCP_ALLOW_URL_VARS=true`: the MCP client library logs the URL it dials, so a secret there would reach the logs.
  A URL that is not a secret (`"url": "${SEARCH_URL}"`, so that one folder serves a stack and a cluster) is what the
  flag is for.
* **Which kinds are allowed** is the deployment's: a local process needs `MCP_ALLOW_STDIO=true`, plain `http` to
  another machine needs `MCP_ALLOW_INSECURE=true` (development only); `https` and loopback need nothing.
* **`"files": true`** on a server shares the images, audio clips and blobs of its results as file artifacts of
  the run, the shape `share_file` gives, under the same 4 MiB and 6 MiB caps
  ([`adam-mcp`](../../crates/adam-mcp/README.md#files-files-true)). They do not count as delivered in the run's
  notes (`RunNotes::shared` is `share_file`'s): a scratch run still ends with a file it shared itself.
* **A server that is down** at startup stops the process with exit 69, so a supervisor restarts it until the server
  is up; a mistake in the files or the policy is 78. A tool call that fails is an error result the model reads.
* A folder without an `mcp.json` connects nothing. **The embedded copy has one**: it names the GitHub MCP server over
  `http` at `http://127.0.0.1:8082/`, the sidecar of the pod (see [GitHub over MCP](#github-over-mcp-read-only)), so a
  coder on the embedded files needs that server running (with nothing there it stops with 69 until it is), and
  `GITHUB_MCP_URL` at the same origin as the file's URL (with another one it stops with 78). A **control plane**
  serves the card and starts runs, which needs no tools, so it connects no server: only `all` and `worker` do.
* **The deployment can give one server a bearer per call.** The coder does this for `github`
  (`McpPolicy::bearer_per_call`, `GITHUB_MCP_URL`): the file says which server exists and holds no credential, a file
  that points `github` at another origin or gives it an `Authorization` header is refused at startup (78), and a
  `stdio` server of that name is left alone with a warning (a folder written before the sidecar keeps working).


#### Extra MCP servers (`ADAM_EXTRA_MCP_FILE`)

A deployment that wants the coder to have more MCP servers than its own `mcp.json` (the embedded copy's `github`, or the
folder's) gives **one more file** instead of a copy of the agent's files. `ADAM_EXTRA_MCP_FILE` names it; the roles that
run workers read it at startup, add its servers to the agent's own **before** `connect_mcp`
(`AgentDef::with_extra_mcp_file`, [`adam-assembly`](../../crates/adam-assembly/README.md#extra-mcp-servers-adam_extra_mcp_file)),
and log `extra MCP servers added to the agent's own` (with the loader's warnings). The chart renders it from its `mcp.*`
values ([chart README](../../deploy/coder/README.md#extra-mcp-servers-web-search-and-context7)), so the prompt and the
shipped files stay in the binary and cannot disagree with it.

```json
{ "mcpServers": {
    "websearch": { "type": "http", "url": "http://search-mcp.ns.svc:8080/mcp",
                   "headers": { "Authorization": "Bearer ${SEARCH_MCP_TOKEN}" }, "optional": true },
    "context7":  { "type": "http", "url": "https://mcp.context7.com/mcp",
                   "headers": { "Authorization": "Bearer ${CONTEXT7_API_KEY}" }, "optional": true } } }
```

* **Same rules as `mcp.json`**: the parser, `${VAR}` in `headers`, `args` and `env`, `tools`, the policy (`MCP_ALLOW_*`: a
  plain `http` URL to another machine needs `MCP_ALLOW_INSECURE=true`, which is one switch for every server of the agent
  and for the thread-tools endpoints a sender announces).
* **A name clash is an error** (exit 78, one `path:line: error:` per name, nothing merged): the file adds servers and
  never replaces the agent's own, `github` included.
* **Timeouts, instructions and prompts.** `timeoutSecs` and `connectTimeoutSecs` set a server's own timeouts (60 s and 30 s without them), capped by the deployment's `MCP_MAX_CALL_SECS` (900 s); what a server says when it initializes is appended to the coder's instructions once, at startup, after its own text (`"instructions": false` leaves it out; the coder's own `github` server says so, its prompt covers it); and a server's prompts are commands named `<server>__<prompt>`, on the card and expanded when a message names one (`"prompts": false` serves none; a command of the coder's folder with the same name wins; the coder's own `github` server says `"prompts": false`). A control plane connects no server, lists none, and refuses a message that names `/<server>__<prompt>` for a server of the folder's `mcp.json` (`invalid params`, one warning at start). See [`mcp.json`](../../docs/reference/agent-files.md#timeouts-instructions-and-prompts).
* **`optional: true`** (also allowed in `mcp.json`): an optional server that is down, refuses its credentials, cannot be
  listed, lacks an allow-listed tool or whose variable has no value is skipped with a warning and the worker starts
  without it (exit 69 is only for a required server that is down). A mistake in the file stays an error even for an optional
  server (a command that does not exist, a refused URL, a server name the model cannot be shown). A header whose `${VAR}` is
  **empty** (and has no default) is an error for a required server (exit 78: `Authorization: Bearer ` is never sent) and a
  skip for an optional one.
* **The variables a `mcp.json` names are this process's secrets.** Every `${VAR}` of the agent's own and the extra file's
  servers (`AgentDef::mcp_env_references`, defaults included) is **hidden from every process a run starts** (the checks,
  `run_command`, `run`, in the coder's own container: `HidingEnvironment` over the environment adds the names to
  every `ExecSpec::hide`, beside the fixed lists `HIDDEN_FROM_CHECKS` and `HIDDEN_FROM_CHILD`), and **its value is
  registered with the [`Redactor`](crate::Redactor) for good** (`Redactor::add_fixed`, which the installation tokens a GitHub
  App mints never push out), so a repository's test script cannot read it with `env` and **the model never sees it**: what a
  tool prints, an error and a step are scrubbed. (Commits are not scrubbed: a file a run writes is committed as it is.) The
  startup log lists the names, the ones left alone and how many values were registered, never a value; the code is
  [`mcp_secrets`](crate::mcp_secrets).
  * **Never hidden**: `PATH`, `HOME`, `LANG`, `LC_*`, `TMPDIR`, `USER`. A file that
    reads one (`"PATH": "${PATH}"` in a stdio server's `env`) would otherwise blank it for every command and redact it from
    every output, so these names are skipped with a warning that names the variable. The server still gets the value when it
    connects. (Skipping rather than refusing to start: a harmless `${HOME}` should not stop the coder.)
    `MODEL_API_KEY` is **not** on that list any more (ADR 0038; it was there only because the coder's OpenCode read it): a file that names it gets it hidden from every command and redacted like any other secret.
* **What keeps those keys from repository code, and what does not.**
  * The coder's own `git` (`add`, `apply`, the tree-id probes) starts from an **empty environment** plus a short allow-list
    (`adam_workspace::confine_git_env`), because a `filter.<x>.clean` that a check script writes to `.git/config` and a
    committed `.gitattributes` would otherwise run in the coder's full environment on its next `git add -A`.
  * With `GIT_SANDBOX_SOCKET` that `git` does not run in the coder's container at all: **the commands that carry no credential run in the
    git sandbox** ([`adam-git-sandbox`](../../crates/adam-git-sandbox/README.md)), a container with no secret, no secret variable, no
    service-account token and a PID namespace of its own (the chart's `git-sandbox` container with run pods: [the git sandbox](../../deploy/coder/README.md#the-git-sandbox)), so the program a repository's configuration names
    (`filter.*`, `textconv`) runs where nothing is readable that the environment hid. The `fetch`, `push` and `ls-remote` that carry the
    token stay in the coder, on the bare mirror, and the mirror's configuration is put back to what the workspace writes before each. Without the variable
    (local mode, run pods off) git runs in the coder's container and **this is not protected**. [The split](../../crates/adam-workspace/README.md#where-git-runs-the-git-sandbox).
  * The process is **non-dumpable** at startup (`harden::make_non_dumpable`, which lives in `adam-service` and is re-exported here,
    and which `adam-agent` calls too; `prctl(PR_SET_DUMPABLE, 0)` through `rustix`'s safe call), so a child of the same user without `CAP_SYS_PTRACE` cannot read `/proc/<coder pid>/environ`.
  * **Remaining**: the one invocation that carries the token (fetch, ls-remote, push) has it in its environment, and the
    mirror repair that removes the configuration keys which would run a program there is a list, not a proof (a writer in the sandbox
    can still change the file between the repair and the command's read of it); a proxy URL with a password in `HTTPS_PROXY` is inherited by git; a process with `CAP_SYS_PTRACE`, or root,
    reads everything (the chart drops all capabilities); a value shorter than four characters is not redacted; and a secret
    a run's code is *given* on purpose (a file the model reads) is as exposed as that act.
* Tests: `tests/environment.rs` (`a_variable_a_mcp_json_names_is_*`, `the_names_the_coders_own_processes_need_*`), `src/config.rs`, `src/redact.rs`, `src/harden.rs`, `src/tools/gitcli.rs` (a malicious filter);
  `adam-assembly/tests/extra_mcp.rs`, `adam-mcp/tests/http.rs` (`an_optional_server_*`).

### Calls at the same time

The calls of one model reply run at the same time (`MAX_PARALLEL_TOOL_CALLS`, 10 by default). Each tool declares what
its call shares with the others: `tools/access.rs` names the scopes (`files`, `commands`, `lsp`) and the classes with
two uses, and `#[tool(parallel = "read" | "write" | "exclusive", path = "path")]` the rest. The list, and why the gates
run alone, is in [the reference](../../docs/reference/coder-agent.md#calls-at-the-same-time); `tests/tool_access.rs`
holds it. `NotesStore::update` is how a call changes the run's notes (a lock per run around load, change and save);
`run_checks`, `commit_and_push` and `open_pull_request` run alone and read the notes once and write them once.
`write_file` and `edit_file` rename a new file over the old, so a read beside them sees one whole file.
Tests: `tests/tool_access.rs`, `concurrent_updates_of_one_run_keep_every_change` in `src/tools/notes.rs`,
`a_read_beside_a_write_or_an_edit_sees_a_whole_file` in `crates/adam-code-tools/src/files.rs`.

### Retry safety

Each tool's side effect runs inside `LlmAgent`'s journaled `tool:<call id>`
step, and each is also idempotent by construction, so a call that dies before
its result is journaled (or a transient retry, which starts at a fresh journal
position) does not duplicate anything: `commit_all` is a no-op without changes,
pushing a commit the remote already has is a no-op (so is moving a continued
branch to a commit it already has), and
`CodeHost::open_pull_request` returns the open pull request of the same head.
The one exception is the comment that a red-accepted update of an open pull request adds: a
crash after it was posted and before the call was journaled posts it again when the call repeats.

### Cancel and rate limits

* **CancelTask** fails the run as `cancelled: ...` (A2A `canceled`) at once and
  fires the step's `CancelToken`.
  `open_pull_request` refuse to act once the token has fired, so a later call of
  the same model turn cannot publish a cancelled run. The model call in flight is dropped too (`adam-llm-agent`'s
  *Cancel*), and the commands of `run_command`, `run` and `run_checks` are killed (process group and the
  session's kill): the task ends `canceled` and the worker is free within milliseconds, not after the model's 30 s or the
  command's `sleep 60` (`a_cancel_ends_the_task_canceled_while_*` in `tests/e2e.rs`). The child is started in
  its own process group, so a terminal Ctrl-C does not reach it; the coder's
  own shutdown and cancel paths do.
* **429 with `Retry-After`** from the model gateway is carried to the runtime
  (`ModelError::RateLimited` -> `AgentError::Transient` with a `retry_after`):
  the retry waits at least that long, whatever the backoff says.

## Images

With `MODEL_INPUT_MODALITIES=text,image` (off by default) `read_file` of a PNG, JPEG, GIF or WebP answers `` `shot.png` is an image (image/png, 120.0 KiB, 800×600), shown to you after this result `` and the picture follows in the history; an SVG is text and a file that is not one of the four is read as before. An image over a limit, or a source (`workspace`) the deployment does not send, is a line (or the binary notice) and never an error. The bytes are `<WORKSPACE_ROOT>/images/<scope>/<sha256>.<ext>` per conversation (`FileImages`, `src/images.rs`: private, no link followed, 64 MiB a scope, **the hash checked on the first read of a file in a process**: a file changed after that is not re-read, the checked bytes are sent), never in the journal or the state after the first step; keeping an image replaces a file planted under its name that would be refused at load (the check and the write are made one at a time in a process, so two worker processes on one volume may each overshoot a scope by one image, as for kept output); the run that keeps images in a scope notes itself in it (`owner`), and the janitor sweeps scopes on their own: one whose conversation has an open run stays whatever `SCRATCH_IDLE_DAYS` is (`0` included), an idle one goes with or without a workspace, and one nobody can place goes after 30 days (`IMAGE_SCOPE_BACKSTOP`). `without_untrusted` drops the lines the system adds about a picture, a file or a link (`is_system_line`), so they name no repository and answer no form. `Sweep` gains the field `images`. **An image is not scrubbed** ([Secrets](../../docs/reference/coder-agent.md#secrets)). Tests: `read_file_of_a_png_is_an_image_for_a_seeing_model`, `a_rewritten_image_file_is_refused_by_its_hash`, `file_images_conformance`, `images_go_with_an_idle_conversation`.

## Configuration

Environment variables (`src/config.rs` is the reference for the coder's own, and
[`adam-service`](../../crates/adam-service/README.md#environment) for `ROLE`, `DATABASE_URL`, `A2A_BEARER_TOKENS`,
`PUBLIC_URL`, `LISTEN_ADDR`, `WORKERS`, `WORKER_ID`, `MODEL_*` and `MCP_ALLOW_*`, which every agent binary reads the same
way; every problem is reported at once at startup):

| Variable | Meaning | Default |
|---|---|---|
| `ROLE` | what this process runs: `all`, `control-plane` or `worker` (see [Roles](#roles)) | `all` |
| `DATABASE_URL` | the run store: `postgres://`/`postgresql://`, `mongodb://`/`mongodb+srv://` or `sqlite://<path>` (one file, one process, `ROLE=all` only) | required |
| `A2A_BEARER_TOKENS` | comma-separated accepted tokens (fail closed: none = no server) | required by `all` and `control-plane` |
| `PUBLIC_URL` | where clients reach the JSON-RPC endpoint (agent card) | required by `all` and `control-plane` |
| `LISTEN_ADDR` | bind address: the A2A server, or a worker's `/healthz` listener | `0.0.0.0:8080` |
| `ACTIVITY_LISTEN_ADDR`, `ACTIVITY_BEARER_TOKENS` | `GET /internal/activity` alone on a listener of its own, behind tokens of its own (none an A2A token; the address without tokens is exit 78), and gone from `LISTEN_ADDR` ([ADR 0083](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0083-the-activity-route-has-a-listener-and-tokens-of-its-own.md), `adam-service`) | unset: the route stays on `LISTEN_ADDR` behind the A2A tokens (deprecated) |
| `A2A_PUSH_ALLOWED_URLS` | turns A2A push notifications **on** and names the webhooks they may reach: comma-separated URL prefixes or hosts ([`adam-service`](../../crates/adam-service/README.md#environment)); a client's webhook that matches none, is not `https` or is a private address is refused | unset: off, the card says so |
| `A2A_PUSH_ALLOW_PRIVATE` | also allow loopback, private and link-local webhooks and `http` to loopback: development only | `false` |
| `A2A_PUSH_GIVE_UP_AFTER_SECS`, `A2A_PUSH_REQUEST_TIMEOUT_SECS` | how long a notification may keep failing before delivery to that webhook is abandoned (1 to 604800), and how long one request may take (1 to 120) | `3600`, `15` |
| `A2A_CARD_SIGNING_KEY_FILE`, `A2A_CARD_SIGNING_KEY_ID`, `A2A_CARD_SIGNING_JKU` | a PKCS#8 PEM key (ECDSA P-256 or Ed25519) that signs the agent card, its `kid` (default: the key's thumbprint) and its `jku` ; the server serves the key set at `/.well-known/jwks.json` | unset: unsigned |
| `A2A_DOCS` | Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, public; `false` turns them off ([`adam-service`](../../crates/adam-service/README.md#environment)) | `true` |
| `ADAM_HOOKS_FILE`, `HOOKS_ALLOW_PROGRAMS` | the deployment's hook programs ([`adam-service`](../../crates/adam-service/README.md#environment), ADR 0050): the ones that apply to the coder are started at startup, and the coder and each subagent of its folder run them before the plugins the folder names. The filter is the **root agent's name** (`coder`), and its set applies to every agent of the assembly, so an `agents` list naming only a subagent starts nothing (a warning names the program). Unset is no hook and behaves as before a program could be declared; a file that names one without `HOOKS_ALLOW_PROGRAMS=true` is exit 78, and so is a program that cannot start (fail closed, the message names it) | unset: no hook program |
| `MODEL_BASE_URL`, `MODEL_API_KEY` | OpenAI-compatible gateway (with `/v1`) and its key | required by `all` and `worker` (key may be empty) |
| `MODEL_WIRE` | the protocol the model gateway is spoken to in (ADR 0097): `responses`, `chat` or `anthropic` (the Messages API: `POST {MODEL_BASE_URL}/messages`, the base URL carries the gateway's prefix); any other word: exit 78. A setting that only fits `chat` (`MODEL_ECHO_REASONING`, a chat-only member of `MODEL_EXTRA_BODY`, and on `responses` a profile's `thinking_budget`) exits 78 on the other wires. **Breaking: the default is now `responses`; set `MODEL_WIRE=chat` for a gateway that speaks Chat Completions only** — **Behind a gateway that bridges Responses to chat** (AISIX forwards Responses unchanged only on a native provider surface: the `openai` adapter, or OpenRouter, Fireworks or DeepSeek when the key declares `apis.responses`; elsewhere, such as Together or DeepInfra, it drops `store`, the `allowed_tools` subset, `reasoning.summary` and `service_tier` and never reads `encrypted_content`), set `MODEL_WIRE=chat` or declare the native surface in the gateway. | `responses` |
| `MODEL` | model alias of the agent | required by `all` and `worker` |
| `MODEL_EXTRA_BODY` | a JSON object merged into every request of the agent's model (on `responses` it may not set `store`, `include`, `input`, `instructions` or `previous_response_id`, nor a chat-shaped member), for a flag that makes a gateway or model emit its reasoning: `{"reasoning_effort":"medium"}`, `{"thinking":{"type":"enabled"}}`, `{"chat_template_kwargs":{"enable_thinking":true}}`. **Not a secret** (it shows in the pod's environment). A request's typed reasoning level wins over the members its model's `reasoningWire` would duplicate (ADR 0063 decision 6). Not JSON, not an object, or a member the runtime owns (`model`, `messages`, `tools`, `tool_choice`, `stream`): exit 78 at startup, the message names the variable and never repeats the value; read by the agent's own model calls only | unset: nothing is added |
| `MODEL_ANTHROPIC_AUTH` | (`MODEL_WIRE=anthropic` only) how the key is sent: `x-api-key` or `bearer` (`Authorization: Bearer`, for a gateway that takes one); another word, or the variable on another wire: exit 78 | `x-api-key` |
| `MODEL_ANTHROPIC_VERSION` | (`MODEL_WIRE=anthropic` only) the `anthropic-version` header; exit 78 on another wire | `2023-06-01` |
| `MODEL_ECHO_REASONING` | (`MODEL_WIRE=chat` only) `reasoning_content` or `reasoning`: keep the model's reasoning in the run's history and send it back under that member name. For a provider that requires it (DeepSeek's thinking mode with tools answers a request without it with a 400); `false` or unset sends none, which is what almost every model wants. Anything else: exit 78 | unset: never sent |
| `MODEL_PROMPT_CACHE_KEY` | `off` or `conversation`: send each request's `prompt_cache_key` (a hash of the conversation id cut to 32 characters), so a gateway with a prompt cache routes one conversation's requests together; a `MODEL_EXTRA_BODY` member of that name wins. Anything else: exit 78 | `off` |
| `DEFAULT_MODEL_CONTEXT_WINDOW` | the context window of the model `MODEL` names, in tokens (1 to 9007199254740991), used only when its profile in `MODEL_ALIASES_FILE` names no `contextWindow` ([ADR 0088](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0088-the-context-window-follows-the-model-and-the-history-budget-is-200k.md)): what each `usage/v1` call report of a call on that alias says as `contextWindow`; a subagent whose `model:` names another alias takes its own profile's window, or reports none. Anything else: exit 78 | unset: the profile's window, else none |
| `MODEL_CONTEXT_WINDOW` | **deprecated** alias of `DEFAULT_MODEL_CONTEXT_WINDOW`: read only when that is unset, with one warning at startup; both set to different values is exit 78 | unset |
| `GITHUB_TOKEN` | push and pull request token (a personal access token); only ever sent to the `ALLOWED_REPO_HOSTS`. Must be unset or empty in App mode | one of this or the App's variables, for `all` and `worker` |
| `GITHUB_APP_ID` | GitHub App mode: the App's application ID or client ID (the JWT's `iss`). See [GitHub credentials](#github-credentials-a-token-or-an-app-installation) | required in App mode |
| `GITHUB_APP_INSTALLATION_ID` | App mode: **pins** the App to one installation (a positive integer), which serves every repository, with no lookup | App mode: this or `GITHUB_APP_OWNERS`, exactly one |
| `GITHUB_APP_OWNERS` | App mode **without a pin**: the accounts (users and organisations) the App may act for, separated by commas or spaces, compared without case, or `*` for every account the App is installed on (a startup warning; refused beside other names). The installation of each repository's owner is found with the App's JWT. The chart's `github.app.owners` | App mode: this or `GITHUB_APP_INSTALLATION_ID`, exactly one |
| `GITHUB_APP_PRIVATE_KEY_PATH`, `GITHUB_APP_PRIVATE_KEY` | the App's private key, a PEM (PKCS#1 as GitHub gives it, or PKCS#8): a file, or inline (`\n` escapes accepted). Exactly one. Parsed at startup | one required in App mode |
| `ALLOW_COMMANDS_NEXT_TO_SECRETS` | roles that run workers: `true` (or `1`) accepts, `false` (or `0`, the default) refuses at startup (**exit 78**), a GitHub App whose private key is a **file** (`GITHUB_APP_PRIVATE_KEY_PATH`) while the commands of a run run in this container (`RUN_ENVIRONMENT=local`): a command runs as the user that can read the file, mints installation tokens and acts as the App at any access tier. Accepted, the coder still logs a warning. `kubernetes`, a key given inline and a token need no acceptance and ignore it. Read as every flag of the coder is (`true`/`1`/`false`/`0`, any case); anything else is exit 78. The chart sets it from `runPods.allowCommandsNextToSecrets`; the operator takes it in `extraEnv` | `false` |
| `ALLOWED_REPO_HOSTS` | comma-separated hosts (`name` for any port, or `name:port`) repositories may live on; the token is scoped to them. The first is also the host `owner/name` stands for when the person writes a repository that way | `github.com` |
| `GITHUB_API_URL` | GitHub REST API root (GitHub Enterprise: `https://<host>/api/v3`; tests and `compose.yaml`: `mock-github`) | `https://api.github.com` |
| `GITHUB_MCP_URL` | where the GitHub MCP server is (`github-mcp-server http`, the sidecar of the pod): an http(s) URL with no credentials, of which only the origin counts. The agent folder's `github` server has to be at that origin, and the coder gives that server the credentials of each call. The chart sets it from `githubMcp.port`; `compose.yaml` points it at `mock-github-mcp`. Read by the roles that run workers | `http://127.0.0.1:8082` |
| `CREATE_REPO_OWNERS` | comma- or space-separated owners (users or organisations) `create_repository` may create repositories for, after the person agrees (not asked under the `bypass` tier). A list **restricts** to exactly these owners. Empty: a **GitHub App** that names its accounts (`GITHUB_APP_OWNERS` as a list, or the pinned installation's account; not `*`) creates for them, and a token creates nothing (the tool is off). The chart's `github.createRepoOwners` | empty |
| `MAX_ACCESS_TIER` | the highest access tier a person may pick for a message: `plan`, `edits`, `auto` or `bypass` (exactly, lower case; anything else is exit 78). The card lists the tiers up to it, the A2A backend refuses a higher one (every role), and the tools check it against the tier in the notes. `bypass` (rename and delete repositories, no consent form) is opt-in. The chart's `accessTiers.max`, the operator's `maxAccessTier` | `auto` |
| `ALLOW_LOCAL_REPOS` | also accept local paths, `file://` and plain `http://` repositories. **Development and tests only** | `false` |
| `WORKSPACE_ROOT` | mirrors, the workspaces of runs, run notes | `/work` |
| `GIT_SANDBOX_SOCKET` | the Unix socket of an [`adam-git-sandbox`](../../crates/adam-git-sandbox/README.md) server, an absolute path (a relative one is exit 78). Set: the `git` commands that carry **no credential** (`status`, `add`, `diff`, `commit` and its plumbing, `worktree`, `config`, the `apply` of a patch, the questions the tools ask) run **there**, in a container with no secret, because git runs what a repository's configuration names and a run controls some repositories (a scratch project, an embedded repository); `fetch`, `push` and `ls-remote` stay here, on the bare mirror, after its configuration has been checked ([`adam-workspace`](../../crates/adam-workspace/README.md#where-git-runs-the-git-sandbox)). The sandbox's container mounts `WORKSPACE_ROOT` at the same path and runs as the same user. A sandbox that cannot be reached makes those commands fail as transient; **they are not run here instead**. Unset (the default; local mode and run pods off): every `git` runs in this container, **unprotected** from the repositories a run controls. The chart sets it, to the socket of its `git-sandbox` container, whenever `runPods.enabled` is on. Read by the roles that run workers | unset |
| `WORKSPACE_SWEEP_SECS` | how often the janitor removes the workspaces of finished runs ([below](#the-workspace-of-a-run)); `0` turns it off | `300` |
| `SCRATCH_IDLE_DAYS` | the idle time of a conversation: how many days after its last task the janitor removes its images ([Scratch projects](#scratch-projects)). A scratch project is never removed: it has no remote, so its workspace is kept | `7` |
| `WORKSPACE_PLACEMENT` | where the files of a run live: `shared`, `affinity` or `isolated` (`a2a-only` is refused; see [Workspace placement](#workspace-placement)) | `shared` |
| `WORKER_ID` | stable identity of this worker (lease identity, and run owner when pinned): 1 to 128 of letters, digits, `.`, `_`, `-`, not starting with `.` | random per process; **required** by `affinity` and `isolated` |
| `WORKERS` | runs advanced concurrently | `4` |
| `MAX_PARALLEL_TOOL_CALLS` | the most tool calls of one model turn that run at the same time, 1 to 32 (else exit 78): the agent's `LlmAgentBuilder::max_parallel`. Which calls may overlap is each tool's declaration (ADR 0049) | `10` |
| `MAX_TOOL_CALLS_IN_FLIGHT` | the most tool calls of the whole process that run at the same time, 1 to 256 (else exit 78): the process's `Pool::ToolCalls`, inside which `MAX_PARALLEL_TOOL_CALLS` bounds one turn (ADR 0065). A call waits up to a minute for a seat and then runs anyway, with a warning: a run never fails because a slot was busy | `4` |
| `MAX_MODEL_CALLS` | the most model calls in flight in the process, 1 to 64 (else exit 78): the process's `Pool::ModelCalls` (ADR 0065). A call that waits five seconds parks the run at the refusal's `retry_after` | `2` |
| `MAX_PROCESSES` | the most processes of the whole worker at once, 1 to 256 (else exit 78): the process's `Pool::Processes` (ADR 0065 slice 3). `run`, `run_command` and the checks take a seat and wait up to a minute; past it the call fails as retryable (`RateLimited`) and the run tries again. `start_command` and a language server take a seat too and hold it until the process and its descendants are gone (a server that is idle counts), so `BACKGROUND_COMMANDS_MAX` and `LANGUAGE_SERVERS_MAX` count inside this pool; a language server that finds no seat in time says to try again | `4` |
| `MAX_GIT_PROCESSES` | the most git processes at once, 1 to 64 (else exit 78): every git that runs in this container (`GitCmd` of a workspace, `LocalGit` of a tool; one run in the git sandbox is not counted) takes a seat of `Pool::Git`, waits up to a minute, then fails as retryable (`RateLimited`); `adam_workspace::govern_git` is called once by `serve` | `2` |
| `COMMAND_MEMORY_MAX` | the memory one command may use: bytes, or `512MiB`, `2GB`; at least 64 MiB (else exit 78). The OS stops a command over it (a systemd scope's `MemoryMax`, else `RLIMIT_AS`) and the result says `stopped: memory limit 2 GB`: not an error, the run goes on. Start logs what the host enforces (`enforcement=`) | a quarter of the RAM, at most 8 GB |
| `COMMAND_CPU_MAX` | the CPU one command may use: cores (`2`, `1.5`) or millicores (`500m`), at least `100m` (else exit 78); a scope's `CPUQuota`, **not enforced** without a systemd user manager that delegates `cpu` | half the cores, at least 1 |
| `MODEL_TOKENS_PER_MINUTE` | the model's tokens per minute, 1 to 100000000 (else exit 78), charged to one bucket the whole process shares (ADR 0065) | unset (no rate) |
| `MODEL_SWITCH_CONFIRM` | whether a run asks its person before its first call on **another model, gateway or wire** than its last call's ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md), decision 5, amended 2026-11-29). `on`: the run says what the switch costs (the provider's cache is lost, so the next call reads the whole conversation again at full price; on another wire the conversation is written again; what the provider kept for the old model, such as encrypted reasoning, is dropped), parks on a question, and calls the new binding only after a yes; any other answer keeps the old model, or ends the run when the old one is not served here any more. `off`: it says the same and goes on. A switch nobody chose (the locked-model fallback, a later run that goes back to the agent's own model, a new default `MODEL`) and a run nobody can answer (a schedule's firing) never wait. Every switch is a journal record (`CoderSettings::model_switch_confirm`, **a new public field: a `CoderSettings` literal needs it**). `on` or `off`; anything else is exit 78 | `on` |
| `MODEL_URGENCY_CEILING`, `MODEL_URGENCY_FALLBACK`, `MODEL_URGENCY_RETENTION` | what a model call may wait for ([ADR 0098](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md), slice D1; no call is sent at another urgency than `interactive` yet, so these are read and checked and nothing more). `MODEL_URGENCY_CEILING`: the laziest urgency the deployment allows, `interactive` (no waiting anywhere), `deferred` or `bulk` (no ceiling). `MODEL_URGENCY_FALLBACK`: what a call does when its client cannot serve the urgency it asked for, `nearest` (the nearest more *immediate* level that is served, never a lazier one, with a log line and a note in the usage report that says what was `asked` and what was `served`) or `fail` (the call is refused with class `Unsupported`). A ceiling that lowers a call is not refused by `fail`. `MODEL_URGENCY_RETENTION`: `allow`, or `forbid` to never choose a mechanism that keeps data at the provider. Any other word is exit 78 | `bulk`, `nearest`, `allow` |
| `MODEL_PARK_LIMIT` | how long a run may wait on the model on a timer, from the first park in a row, before it fails with the last reason: a model call the gateway refused under `MODEL_AUTH=injector` parks the run and is made again, and so does a gateway that cannot be reached once the retries are spent (ADR 0067; `CoderSettings::model_parking`, the agent's `LlmAgentBuilder::model_parking`); whole seconds or a number with `s`, `m`, `h` or `d`, 60 s to 30 d (else exit 78). A park until woken stops the background commands as a question does, the run's own or a child's it waits on (the root shows the child's reason and wakes it through a message or a resume, ADR 0067 decision 5). **Breaking:** `CoderSettings::model_parking` is a new public field: a `CoderSettings` literal needs it (or `..CoderSettings::new()`) | `24h` |
| `MAX_CHECK_CYCLES` | failed `run_checks` in a repository before the agent must stop | `3` |
| `SCRATCH_CHECK_CYCLES` | the same for a scratch project, counted apart (at least 1) | `5` |
| `CHECK_TIMEOUT_SECS`, `CHECK_OUTPUT_TAIL_BYTES` | limits of one `run_checks` (and of one `run_command` and one `run`): the time limit is also **the most a call's `timeout` may ask for**; the output size is what is shown of a long output, a quarter of it the head and the rest the tail (the whole is kept) | `900`, `16384` |
| `BACKGROUND_COMMANDS_MAX`, `BACKGROUND_COMMAND_MAX_SECS`, `BACKGROUND_SWEEP_SECS` | commands of one run that keep running at once (1 to 16), how long each may run (60 to 86400 s), and how often each worker's sweep stops the commands of a run that is over, carries out a stop another worker asked for, and beats (1 to 3600 s; a record is a dead worker's when its beat is older than the larger of three sweeps and 60 s: the same value on every worker, clocks within 60 s). **`0` is refused** (exit 78, the message names the variable): the bound of the three is what keeps a process from outliving its run | `4`, `3600`, `15` |
| `LANGUAGE_SERVERS`, `LANGUAGE_SERVER_IDLE_SECS`, `LANGUAGE_SERVERS_MAX` | the language server tools: `on` or `off` (anything else is exit 78; `off` removes the three tools); how long a server that no call uses is kept (30 to 86400 s); the most servers a worker holds (1 to 32; the least recently used idle one is stopped for the next) | `on`, `600`, `4` |
| `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL` | identity of the commits | `adam-coder`, `adam-coder@users.noreply.github.com` |
| `PR_DRAFT` | open pull requests as drafts | `false` |
| `MCP_ALLOW_STDIO` | let the folder's `mcp.json` start local processes (`command` servers). The file would decide what this process runs, with its rights: leave it off unless the image ships the server. The shipped `mcp.json` does not need it any more (the GitHub server is the sidecar, over http); the chart and `compose.yaml` still set it for one release, for an agent folder written before the sidecar. The image does not set it (it also carries `adam-agent`, which must refuse local processes unless its own deployment opts in) | `false` |
| `MCP_ALLOW_INSECURE` | let it reach plain-`http` MCP servers on other machines (`localhost` and loopback never need it). **Development only**: requests and headers cross the network in the clear | `false` |
| `MCP_ALLOW_URL_VARS` | let it write `${VAR}` in a server's `url`. Off because the MCP client library logs the URL it dials (credentials belong in `headers`, where `${VAR}` always works); turn it on only if that log is filtered | `false` |
| `MCP_MAX_CALL_SECS` | the longest one MCP server is waited for, a call and a connection each: what `timeoutSecs` and `connectTimeoutSecs` ask for and the defaults (60 s and 30 s) are lowered to it, and a value the file asks for is at least 1 s in `mcp.json` or the extra file (1 to 86400); a larger value is lowered to it, with a warning at startup | `900` |
| `THREAD_TOOLS_MAX_CALL_SECS` | the longest a call to a tool of the thread's tools endpoint is waited for, whatever time the tool says it may take (1 to 86400); a tool that says nothing is waited for 60 s | `3600` |
| `RUN_ENVIRONMENT` | where a run's commands run: `local` (this container: on a desktop, the person's own work sandbox) or `kubernetes` ([a pod for each run](#a-pod-of-its-own-for-each-run)). Anything else: exit 78 | `local` |
| `RUN_POD_TEMPLATE_FILE` | with `kubernetes`: the Pod (YAML or JSON) every run pod is made from; an existing file, read and checked at startup (the chart's `runPods` ConfigMap; the run container's CPU and memory requests must be Kubernetes quantities, they are the pod's shape in the `sandbox` usage) | required with `kubernetes` |
| `RUN_POD_NAMESPACE` | with `kubernetes`: the namespace the run pods are made in | the ServiceAccount's namespace file; required when there is none |
| `RUN_POD_INSTANCE` | with `kubernetes`: the release's `app.kubernetes.io/instance`, which finds this deployment's pods; a label value | required with `kubernetes` |
| `RUN_POD_CONTAINER` | with `kubernetes`: the container of the template the commands run in | `run` |
| `RUN_POD_EXEC_BINARY` | with `kubernetes`: the program that runs a command in a pod (the image ships `adam-kube-exec`) | `adam-kube-exec` |
| `RUN_POD_READY_TIMEOUT_SECS` | with `kubernetes`: how long a pod may take to be ready (scheduling, the first pull of the image on a node) | `300` (the chart: `600`) |
| `RUN_POD_IDLE_SECS` | with `kubernetes`: how long no command may have used a pod (and none runs in it) before it is deleted; the next command makes another. `0` keeps it until its run ends | `900` |
| `RUN_POD_WAIT_SECS` | with `kubernetes`: how long a run waits, trying again with a growing pause, for a pod the cluster cannot give now, before the tool fails | `600` |
| `ADAM_AGENT_DIR` | the folder that holds `agent/` (or `agent/` itself): the prompt, card, skills, subagents and `mcp.json`, **read once at startup by every role**; it must be an existing directory (exit 78 naming the variable otherwise). See [A folder at run time](#a-folder-at-run-time-adam_agent_dir) | unset: the copy embedded in the binary |
| `ADAM_EXTRA_MCP_FILE` | roles that run workers: a file of extra MCP servers in the shape of `mcp.json`, **added** to the agent's own (the folder's, or the embedded copy's) before they connect; it must be an existing file (exit 78 naming the variable otherwise). A server name the agent already has is refused (exit 78, nothing is replaced). It is read with the loader of `mcp.json` (`${VAR}`, `tools`, `optional`). See [Extra MCP servers](#extra-mcp-servers-adam_extra_mcp_file) | unset: only the agent's own servers |
| `ADAM_REFERENCES_FILE` | roles that run workers: a file `{"references": [{"name", "url", "branch"?, "description"}]}` of repositories to **read** beside the one a run works on and never write, **added** to the `references:` of the agent's files ([References](#references)); it must be an existing file of valid references whose addresses the workspaces' policy accepts (exit 78 naming the variable or the reference otherwise), and a name the agent already declares is exit 78 too | unset: only the agent's own references |
| `MEMORY_URL` | roles that run workers: the deployment's L2 lesson store, named by the scheme its adapter takes (`mongodb://`/`mongodb+srv://`, `postgres://`/`postgresql://` or `redis://`/`rediss://` (TLS), the Redis adapter [`adam-memory-redis`](../../crates/adam-memory-redis/README.md); any other scheme is exit 78, [ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) decisions 4, 11 and 12, the parse [`adam-service`](../../crates/adam-service/README.md) shares with `adam-agent`). Set: a prepared repository's approved lessons follow its `AGENTS.md` block, served by the audience `repository:<host>/<owner>/<name>` ([Project instructions](#project-instructions)); a store that cannot be reached at startup is a warning and no lessons. The URL is never logged (it may carry a password). **Breaking:** `WorkerConfig::si_memory` and `si_memory_dir` are new public fields (a literal needs them), and `CoderSettings::memory` is a new public field: a `CoderSettings` literal needs it (or `..CoderSettings::new()`) | unset: no L2, and the prepare result is as it always was |
| `SI_MEMORY` | roles that run workers: the deployment's ceiling on the self-improvement memory (L1), `on` or `off`; anything else is exit 78 ([ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) decisions 11 and 12). It only narrows the agent folder's `si_memory:` key (the shipped folder has none, so it is on); `off` offers neither `si_recall` nor `si_record` and leaves the first request byte-identical to what it was | `on` |
| `SI_MEMORY_DIR` | roles that run workers: the folder L1 keeps its problems in, an existing directory (exit 78 otherwise), opened with the folder adapter. **No default**: memory on with no folder means L1 is absent, the process says so once and runs go on without it. A folder that cannot be opened is a warning and runs go on without it. Set (and on), `si_recall` and `si_record` load as the lazy `memory` group: one loader line more in the first request, scoped by the agent (`coder`) and the sender of the message (the A2A subject), scrubbed with the coder's redactor. `MEMORY_URL`'s store is added to the same handle (the one built for the repository lessons, not a second connection), so `si_recall` shows the audience's lessons after the L1 problems. The handle also asks for the **outcome observer** (ADR 0081 decision 7): `run_checks` reports each check it ran (`si.check`: passed, and whether it fails on the base too), and the attempts the run recorded with `si_record` before it are stamped a success or a failure from that, never from what the model says; a check that fails on the base too stamps nothing. See [`si_memory`](src/si_memory.rs) | unset: no L1 |
| `MEMORY_PROMOTION` | the promotion pass between L1 and L2 ([ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md) decision 7): `off`, `builtin` or `a2a`, case ignored. **`off` is the default** and reads no other `MEMORY_PROMOTION*` variable. Anything else is **exit 78**, as is `builtin` or `a2a` with no `MEMORY_URL` (no L2), no `SI_MEMORY_DIR` (no L1), or, for `a2a`, no `MEMORY_PROMOTION_URL` or no `MEMORY_PROMOTION_TOKEN`; a delegate variable beside `builtin` is exit 78 too. The pass runs as a scheduled run (a parked run, [ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)) whose state holds the watermark. **Slice P2 builds the schedule and the settings, not the adapters:** a valid `builtin` or `a2a` is refused at startup with exit 78 and a message that says the adapter is not built (the built-in pass needs a durable evidence store and a reviewer, the delegate is slice P3), so a deployment is never served with the pass silently off. Read by the worker roles of `adam-agent` and of `adam-coder`. **Breaking:** `WorkerConfig::promotion` is a new public field (a literal needs it). | `off` |
| `MEMORY_PROMOTION_SCHEDULE` | a five-field cron expression for the pass, evaluated in UTC (the syntax of a schedule's `cron:`, [ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md) decision 7); a bad one is exit 78. A downtime runs one pass, not one for each missed due time | `0 */6 * * *` (every six hours) |
| `MEMORY_PROMOTION_URL` | `a2a` only: the delegate's A2A endpoint, `https`, or `http` on a loopback host (`localhost`, `127.0.0.1`, `[::1]`); credentials in the URL are refused. Never logged. Required with `a2a` | (none) |
| `MEMORY_PROMOTION_TOKEN` | `a2a` only: the delegate's bearer token, read from the environment of a Secret and never from a file; never logged or shown by `Debug`, and scrubbed from run steps like any variable named `*_TOKEN`. Required with `a2a`: no token means no delegation | (none) |
| `MEMORY_PROMOTION_TIMEOUT` | how long one pass may take before it is abandoned and counted as failed (the watermark does not move; the next due time tries again): whole numbers with a unit, largest first (`30s`, `10m`, `1h30m`); a bad value is exit 78 | `10m` |
| `MEMORY_PROMOTION_LABEL_KEY` | optional: the secret the L1 scope labels are keyed with (an L1 scope is filed in L2 as `l1:` and 16 hex digits of an HMAC-SHA-256 of its key, so a reader of L2 or a delegate sees how many scopes agreed and never which). Unset: a key derived one-way from `MEMORY_PROMOTION_TOKEN` (`a2a`) or a fixed tag (`builtin`, whose labels never leave L2). Changing it, or the token it derives from, files new evidence under new labels; nothing is lost | (derived) |

Everything from `MODEL_BASE_URL` down, except `ADAM_AGENT_DIR` (every role reads that one), is read by the roles that run workers (`all`, `worker`)
only (the `MCP_ALLOW_*` flags too: a control plane connects no MCP server), and arrives in `Config::worker`, a `WorkerConfig` that is `Some` exactly for those roles.
A control plane neither needs nor validates any of it (see [Roles](#roles)).

**Removed variables.** `OPENCODE_MODEL`, `OPENCODE_COMMAND` and `OPENCODE_BINARY` are ignored, each with one warning at startup that names the variable and never its value
([ADR 0038](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0038-the-coder-drops-opencode-and-adam-acp-stays-a-library.md); `Config::ignored`, `tests/binary.rs`: `a_removed_variable_is_logged_once_at_startup`). So are the eleven variables of the removed
devcontainer path ([ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md)):
`CONTAINER_HOST`, `DEVCONTAINER_DEFAULT_IMAGE`, `DEVCONTAINER_NETWORK`, `DEVCONTAINER_DEPLOYMENT_ID`,
`DEVCONTAINER_UP_TIMEOUT_SECS`, `DEVCONTAINER_SETUP_TIMEOUT_SECS`, `DEVCONTAINER_PREPULL`, `DEVCONTAINER_CLI`,
`DEVCONTAINER_PODMAN`, `DEVCONTAINER_CACHE_DIR`, and `DEVCONTAINER_RUNTIME` except its `podman` value, which is **exit 78**
(the deployment asked for the removed path). The checks and commands do not see `GITHUB_TOKEN`,
`GITHUB_APP_PRIVATE_KEY`, `DATABASE_URL`, `A2A_BEARER_TOKENS` or `MODEL_API_KEY`.

### Traces

`OTEL_EXPORTER_OTLP_ENDPOINT` turns on OTLP/HTTP traces ([ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md)):
the runtime's `adam.run` and `adam.child` spans are exported beside the JSON log, and `OTEL_SERVICE_NAME` names
the service (`adam` when unset). Unset or blank: no exporter and no thread, and the log is exactly what it was. A
value the layer refuses is one warning at startup and tracing stays off; a failed export is the SDK's own log line,
never a run's failure. The batch is flushed before the process exits. Source: [`adam-otel`](../../crates/adam-otel/README.md)
(`adam_otel::init`), which composes the subscriber for every binary.

### Workspace placement

`WORKSPACE_PLACEMENT` is parsed with `adam_host::Placement` (case-insensitive; unset or blank means
`shared`) by the roles that run workers, together with `WORKER_ID`. It decides where a worker keeps
its files and whether a run stays on one worker
([ADR 0002](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0002-workspace-placement.md)):

| `WORKSPACE_PLACEMENT` | Worker root | Runs | `WORKER_ID` |
|---|---|---|---|
| `shared` (default) | `WORKSPACE_ROOT`, one volume mounted by every worker (RWX); guarded by the mirror lock of [`adam-workspace`](../../crates/adam-workspace/README.md) | any worker steps any run | optional |
| `affinity` | `WORKSPACE_ROOT/<WORKER_ID>` | pinned to the worker that first claimed them | required |
| `isolated` | `WORKSPACE_ROOT`, a volume of this worker only (a PVC per worker) | pinned | required |
| `a2a-only` | | refused: every tool of the coder needs a workspace | |

* A pinning placement (`affinity`, `isolated`) makes `serve` build the runtime with
  `ClaimScope::Pinned` (`adam_service::claim_scope_for`) and `worker_id = WORKER_ID` (`RuntimeOptions::claim_scope`,
  `RuntimeOptions::worker_id`); a worker logs its `placement`, `worker_id` and `root` (`workspace placement`). The id must survive restarts (a StatefulSet pod name): a run stays
  with the worker of that name. Without `WORKER_ID` the process exits 78, naming the variable.
* `a2a-only` exits 78 for `all` and `worker`: a host whose agents only call remote agents (the
  orchestrator) can use the placement, the coder cannot. A `control-plane` reads neither variable.
* **Known limitation: a pinned run whose worker never returns is stranded.** No other worker
  claims it and nothing reports it. Adoption is future work. Keep worker ids stable, and do not
  scale a pinned deployment in.
* Without a placement that fits, two workers on two disks fork a run silently: a second clone, a
  second branch and a second pull request (the ADR has the chain).

### Roles

`ROLE` is parsed with `adam_host::Role` (`all`, `control-plane`, `worker`; case-insensitive;
unset or blank means `all`). Anything else is a configuration error (exit 78) that names
`ROLE` and the accepted values. The process registers its parts as components of an
`adam_host::Host`, which starts only those the role runs. The components, the store, the
notifications and the drain are [`adam-service`](../../crates/adam-service/README.md#the-process)'s
`serve`, shared with every agent binary; `adam-coder` reads its files, builds its agent and hands it over
(`src/serve.rs`).

| Role | Starts | Listener | Workspace root |
|---|---|---|---|
| `all` (default) | the A2A server and the workers, in one process: today's behaviour | A2A and `/healthz` on `LISTEN_ADDR` | created |
| `control-plane` | the A2A server (`serve`, `src/serve.rs`) over a `Runtime` with the agent's `CoderStarter` and its helpers' starters only (`AgentDef::session_starters`: `coder/explorer`, `coder/reviewer`, for a person's sessions), used to start, deliver to, cancel and view runs; `run_worker` is never called. (`Coder::control_plane_with` and `control_plane_capped` are the library's embeddable front: they register the coder's starter alone and serve no sessions) | A2A and `/healthz` on `LISTEN_ADDR` | **not** created |
| `worker` | `Runtime::run_worker`, and a listener that answers `GET /healthz` (`200 ok`, the route the A2A router serves) and nothing else | `/healthz` only on `LISTEN_ADDR` | created |

Every role also runs the component `notify` (below). The roles meet in the Postgres store (the
run record's version compare-and-swap, and leases), so any number of each can share one
database; the store is what is correct, and `notify` only makes it fast.

**Live events and wake-up across processes.** Every process builds one
[`PgNotify`](../../crates/adam-notify-postgres/README.md) over the store's own connection pool and runs
its listener as the host component `notify` (a worker component in `all` and `worker`, which
stops only after the `worker` component has finished, so the last step's events and signals
are still sent; a control-plane component in `control-plane`). It logs
`listening for notifications` once `LISTEN` is active. With it:

* A run started or answered through a control plane wakes an idle worker in another process at
  once, instead of at its next poll (250 ms).
* A cancel reaches the step running in another process at once, instead of at the worker's
  next read of the run.
* The control plane's A2A stream carries the `Step`, `Progress`, `Custom` and `Artifact` events of a
  run a worker steps as they happen, not only the states and artifacts it finds by polling.

It is Postgres only (MongoDB has no equivalent here, and `adam-service` is Postgres only), needs
no variable, and changes nothing about correctness: `NOTIFY` is at most once and not durable,
polling stays on at 250 ms, and a run completes with the listener gone, only later. The
listener holds one connection of the store's pool, and needs a direct or session-mode
connection: behind a transaction-mode pooler (PgBouncer's default) `LISTEN` silently does
nothing and the system falls back to polling. A library user gets the in-process behaviour from
`Coder::new` and `Coder::control_plane`, or passes their own `LiveSignals` to
`Coder::new_with` and `Coder::control_plane_with`.

By default any worker may lease any run at any step. Several workers therefore need a
[workspace placement](#workspace-placement).

**Required variables by role**

| Variable | `all` | `control-plane` | `worker` |
|---|---|---|---|
| `DATABASE_URL` | yes | yes | yes |
| `A2A_BEARER_TOKENS`, `PUBLIC_URL`, and the optional `A2A_PUSH_*`, `A2A_CARD_SIGNING_*` and `A2A_DOCS` | yes (the optional ones if set) | yes (the optional ones if set) | not read |
| `MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL`, and `GITHUB_TOKEN` or the `GITHUB_APP_*` variables | yes | not read | yes |
| the rest of the table above (`OPENCODE_*` too, which are removed and only warned about, `ALLOWED_REPO_HOSTS`, `ALLOW_LOCAL_REPOS`, `GITHUB_API_URL`, `WORKSPACE_ROOT`, `GIT_SANDBOX_SOCKET`, `WORKSPACE_PLACEMENT`, `WORKER_ID`, `WORKERS`, `MAX_CHECK_CYCLES`, `SCRATCH_CHECK_CYCLES`, `CHECK_*`, `GIT_AUTHOR_*`, `PR_DRAFT`) | read, defaulted | not read | read, defaulted |

A missing required value is a configuration error (exit 78) listed with every other problem.
What a role does not read it does not validate either: a worker ignores `A2A_BEARER_TOKENS` and
`PUBLIC_URL`, and a control plane ignores a malformed `GITHUB_API_URL` or `WORKERS=0`.

**A control plane needs no model or GitHub configuration.** Starting a run needs only the
agent's name and its `init`, which `CoderStarter` provides (`CoderAgent::init` delegates to it, so
the two cannot disagree). `serve` builds the model client, the GitHub client, the workspaces and
the `CoderAgent` (`build_agent`, which also creates the workspace root) only when
`Config::worker` is `Some`; otherwise it registers the starter only (`Coder::control_plane`). A control plane
never steps a run, so a `run_worker` on it would claim nothing (`adam-runtime` claims only
registered agents, not starters). The library keeps `Coder::new(store, CoderAgent, ..)` for
processes that step runs. See [ADR 0001](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0001-library-first-host-roles.md),
decision 6.

`SIGTERM` stops the control plane first (open connections get 10 seconds), then the workers,
without a bound, so they finish and commit the steps they are in. A component that stops on its
own stops the others and ends the process with a `HostError`, exit 70.

### Which repositories, and where the token goes

The repository URL comes from the model, which took it from the user, so it
is treated as hostile input. The GitHub credential (the token, or the App's installation
token) is bound to `ALLOWED_REPO_HOSTS`
twice over, and a third layer decides whether the repository may be used at all:

0. **Only a repository that is granted.** `prepare_workspace` refuses, before
   anything else, a repository that the person did not name in their own messages
   of the run and did not agree to add (see [the rules](#the-rules-in-code)); quoted findings do not name
   one.
1. `Workspaces::allow_hosts` refuses any other host before a process is
   spawned, a request is made or a credential is asked for (the model gets the
   reason as a tool error). URLs with embedded credentials, ssh/scp forms, and
   anything that is not `https://<host>/<owner>/<repo>` are refused by the
   parser, and git is handed the URL rebuilt from the parsed parts, never the
   raw string.
2. The credentials are a `ScopedToken` for the same hosts (a `HostScoped<GitHubApp>` in App mode, which
   checks the host *before* it signs anything or calls GitHub), which refuses
   every other host even if a caller forgot the check.

Local paths, `file://` and plain `http://` are refused unless
`ALLOW_LOCAL_REPOS=true`, which exists for development and tests; local
remotes never receive the token.

### GitHub credentials: a token or an App installation

A worker authenticates to GitHub one of two ways, **exactly one**
([ADR 0009](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0009-github-per-installation-read-through-mcp.md)), and an App one of two ways, **exactly one**
([ADR 0017](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0017-a-github-app-works-on-every-account-it-is-installed-on.md)):

| | token | GitHub App, pinned | GitHub App, by owner |
|---|---|---|---|
| Variables | `GITHUB_TOKEN` | `GITHUB_APP_ID`, `GITHUB_APP_INSTALLATION_ID`, and one of `GITHUB_APP_PRIVATE_KEY_PATH` (a file) or `GITHUB_APP_PRIVATE_KEY` (the PEM; `\n` escapes accepted) | `GITHUB_APP_ID`, **`GITHUB_APP_OWNERS`**, and the key |
| `GITHUB_TOKEN` | required | must be unset or empty | must be unset or empty |
| Whose | a person's, until it is revoked | the App's, scoped to what the App was granted on the one installation; its tokens last an hour | the App's, on the installation of each owner; one token for each |
| Which repositories | every one the token reaches | every one of that installation, no lookup | those of an owner on the list, whose installation is found with the App's JWT (`GET /orgs/{owner}/installation`, then `GET /users/{owner}/installation`) |
| Credentials | `ScopedToken` for `ALLOWED_REPO_HOSTS` | `HostScoped<GitHubApp::new>` for the same hosts | `HostScoped<GitHubApp::discovering>` for the same hosts |

**`GITHUB_APP_OWNERS` is required without a pin and has no default: fail closed.** A public App can be installed by
anyone (*verified 2026-10-03*, docs.github.com "Making a GitHub App public or private"), so "the App is installed on this
account" says nothing about whether the deployment wants it to act there: a prompt-injected "push this to
`attacker/repo`" would otherwise get a working token for any account that installed the App. The list is checked
**before anything is looked up or signed**, for every path (git, REST, `create_repository`, and the GitHub MCP reads), and
`CREATE_REPO_OWNERS` and `ALLOWED_REPO_HOSTS` still apply on top. `*` says every account the App is installed on, on
purpose, and logs a warning at startup. A private App can only be installed on its own account (*verified 2026-10-03*,
same page), so working across accounts needs a public (or an enterprise-owned: *unverified*) App.

Both set, an App set that is partial (`GITHUB_APP_ID` without the key, a key with both its file and its variable),
**neither the pin nor the owners**, **a pin together with owners**, **owners with a token**, `*` beside other names, an
owner that is no account name, an installation ID that is not a positive integer, a key file that cannot be read, and a
key that is not an unencrypted RSA key in PEM form (PKCS#1, as GitHub lets the owner download it, or PKCS#8) are
configuration errors: exit 78, every problem listed, the name of the variable and never a value. **So is a key file with the
commands in this container** unless `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` accepts it ([Access tiers](#access-tiers-what-the-person-lets-it-do-alone);
`WorkerConfig` has a new field, `allow_commands_next_to_secrets`, so a struct literal of it needs it). The key is
**parsed at startup**, so a deployment learns of a bad one when it rolls out, not at the first push. A rotated
key needs a restart. `GITHUB_APP_ID` is the App's application ID or its client ID (the JWT's `iss`).
**Breaking change of what the model gets: `read_file` pages.** A call with no range used to answer the whole file (cut at 256 KiB) and now answers
its first page of at most 2,000 lines or 50 KiB, each line behind its number, with a last line that says where the next page starts (`[more: ...
next page: offset=N]`) or that it is the end (`[end: ...]`). `start_line` and `end_line` still work as the old names of `offset` and `limit` (and with
`offset` are refused), but a range now answers lines with numbers and one final line, where it answered the bare lines; a negative `offset` reads from the
end. A client or a test that read the text of a `read_file` result as the file has to drop the numbers and the final line (the rule is in
[Paged reads](#paged-reads-read_file-list_files-find_files-search_files)). The library has one new default method, `Tool::paged()`, and a macro option,
`#[tool(paged)]`: a tool that pages declares it, and the loop no longer takes an `offset` in a schema for a page.
**Breaking change of the library's API:** `GitHubAppConfig::installation_id: u64` is now `installations: AppInstallations`
(`Pinned(u64)` or `Owners(AppOwners)`), so code that builds or reads a `GitHubAppConfig` has to say which;
`GitHubAuth::finds_installations()` says whether the installation is found by owner, and `WorkerConfig` has a new field,
`github_mcp_url`. What an App by owner
does with an account (the account cache, the 60 seconds a "not installed" is believed, the token slot of each
installation, the errors) is [`adam-workspace`'s](../../crates/adam-workspace/README.md#github-app-credentials) and
ADR 0017's D3.

```mermaid
sequenceDiagram
  participant S as a step (clone, push, pull request)
  participant C as credentials (HostScoped, then GitHubApp)
  participant G as GITHUB_API_URL
  participant R as the redactor
  S->>C: token_for(repository)
  C->>C: the host is in ALLOWED_REPO_HOSTS? (else refused, nothing is signed)
  alt a cached token has more than 5 minutes left
    C-->>S: the cached token
  else none, or about to expire (one caller at a time)
    C->>G: POST /app/installations/{id}/access_tokens (Bearer: a JWT, RS256, iat now-60s, exp now+540s)
    G-->>C: 201 {token, expires_at}
    C->>R: add(token)
    C-->>S: the new token
  end
  S->>G: git: x-access-token:token, REST: Bearer token
```

```mermaid
stateDiagram-v2
  [*] --> Empty: startup, the key is parsed
  Empty --> Fresh: minted
  Fresh --> Expiring: 5 minutes or less left
  Expiring --> Fresh: minted
  Empty --> Empty: a mint failed, nothing cached
  Expiring --> Expiring: a mint failed, the next call tries again
```

A token the App minted is a secret from the moment it exists: the redactor is shared, and the credentials add
each token they hand out (up to `2 * MAX_CACHED_INSTALLATIONS`, 128, are remembered, oldest forgotten first: two for each
installation an App by owner can hold a token for), so a tool result, an error or a
log line that quotes one is scrubbed (the App's PEM and its Base64 body are registered at startup). The key is
hidden from the project's commands as `GITHUB_TOKEN` is; a key file is a path, and sits
wherever the deployment mounted it (the chart: `/var/run/secrets/github-app/private-key.pem`, read-only, mode
0440, group `fsGroup`).

A refused mint is told to the person as it is for a bad token: `401`, `403` and `404` from GitHub are an
authentication error that names `GITHUB_APP_ID`, `GITHUB_APP_INSTALLATION_ID` (for an App by owner, `GITHUB_APP_OWNERS`
in its place: the hint says the owner has to be on the list) and the key, and a run that ends at one fails naming them (and
that the App must be installed on the repository, with write access to its contents and pull requests). An owner the
App is not installed on, one that is not on the list, and a suspended installation are errors of their own that name
the App and the owner. A rate limit is a rate limit (with the wait GitHub asked for), and a `5xx` or a transport
failure is transient. The token endpoint is `{GITHUB_API_URL}/app/installations/{id}/access_tokens`, so GitHub
Enterprise Server and a mock need no other variable. The deployment's own example is
`dev/compose.github-app.yaml` (an init service makes a throwaway key; the mock gives an installation token that
lasts four minutes, so the coder renews it all the time) and `deploy/coder` (`github.auth: app`).

### GitHub over MCP: read-only

The coder **reads** GitHub (the files, branches, commits, issues and pull requests of any repository its credentials
can see, including repositories it was not given) through the official
[GitHub MCP server](https://github.com/github/github-mcp-server), and **writes** only through its own tools. The
server runs in `http` mode as a **sidecar** of the pod and **holds no credential**: it reads the token of each request
from its `Authorization` header, and the coder sends the credentials of each call
([ADR 0017](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0017-a-github-app-works-on-every-account-it-is-installed-on.md), D4, which changes
decision 8 of [ADR 0009](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0009-github-per-installation-read-through-mcp.md)). The shipped
`agent/mcp.json`:

```json
{ "mcpServers": { "github": {
  "type": "http",
  "url": "http://127.0.0.1:8082/",
  "tools": ["search_repositories", "get_file_contents", "list_branches", "list_commits", "get_commit",
            "search_code", "list_issues", "issue_read", "search_issues", "list_pull_requests", "pull_request_read"] } } }
```

* **Read-only twice over.** The sidecar is started with `--read-only` (it offers no write tool) and four toolsets
  (`github-mcp-server http --read-only --toolsets context,repos,issues,pull_requests --listen-host 127.0.0.1 --port
  8082`: the chart's `githubMcp`, the `github-mcp` service of `compose.yaml`), and the `tools` allow-list names eleven
  reads, so the model sees `github__search_repositories`, `github__get_file_contents`,
  `github__list_branches`, `github__list_commits`, `github__get_commit`, `github__search_code`, `github__list_issues`,
  `github__issue_read`, `github__search_issues`, `github__list_pull_requests` and `github__pull_request_read`, after
  the coder's own tools, and nothing that writes. Pushes and pull requests go through `commit_and_push` and
  `open_pull_request`, behind the gate. Reading a repository there does not put it in the workspace and does not make
  it one the person named: it still cannot be pushed to ([the rules](#the-rules-in-code)). A tool the server does not
  list stops the coder at startup (the allow-list is checked), so a change of the server's tool names cannot go
  unseen.
* **The credentials are the coder's, chosen per call.** The deployment binds the server's name and origin
  (`GITHUB_MCP_URL`, `http://127.0.0.1:8082` by default) to a `GitHubReadBearer` (`src/github_mcp.rs`, an
  `adam_mcp::CallBearer`). For each call it reads what the call is about (`target_of`: the `owner` and `repo` of the
  arguments, or for a search the one non-negated `repo:`, `org:` or `user:` of its `query`) and asks the coder's own
  credentials for a token for that repository on the first of `ALLOWED_REPO_HOSTS`: the **host check, the redactor and
  the cache are the ones `git` and the REST calls go through**. With a **token** (`GITHUB_TOKEN`, sent as `Bearer` on
  every call) or a **pinned App installation** (the installation token the coder minted, the same one for every
  call) the call's subject only chooses what the credentials look at: one token serves any call, a search that names
  no account included. A refusal of the credentials (`Auth`, `Invalid`, `NotFound`) is an error result the
  model reads, and nothing is sent to the server; `RateLimited` and `Transient` fail the step transiently and it is
  retried (nothing was sent). **An App by owner** (`GITHUB_APP_OWNERS`, no pin) needs a call to be about **one account**:
  a search that names none or several (`org:a org:b`) is an error result that says to give `owner` (and `repo`) or one
  `org:`, `user:` or `repo:`, and `github__get_me` (the authenticated *user*, which an App is not: the server's `GET /user`
  is a `403` for an installation token) is an error result; neither is sent, and no installation is looked up for a
  guess. The shipped `mcp.json` does not list `get_me`, so the model is not offered a call that could only fail; the
  refusal stays for a folder that lists it. The call's owner then decides the installation, through `GitCredentials::token_for`, so the owner list, the
  account cache and the token cache apply. The model's arguments are untrusted: an `owner` or `repo` with a character outside
  `A-Z a-z 0-9 . - _` is never put in a URL.
* **No credential in the file, none in the server.** A file that gives `github` an `Authorization` header, or points it
  at another origin than `GITHUB_MCP_URL`, is refused at startup (exit 78, naming the server and `GITHUB_MCP_URL`):
  a bearer the deployment gave for one place is never sent to another. The tools are listed at startup with the
  placeholder `ghs_adam_listing_only`, which has the form of an installation token and is not a credential: the
  server's `tools/list` makes **no request to GitHub** (*verified 2026-10-03* against `github-mcp-server` v1.12.2
  built from source by `go install`, by `the_embedded_agent_connects_the_real_github_mcp_server`: the mock GitHub has
  received zero requests when the coder is ready). A token whose prefix the server does not recognise (`ghp_`,
  `github_pat_`, `gho_`, `ghu_`, `ghs_` and the old 40-hex form are) is refused by it with a `400`, and a request with
  no header with a `401` (*verified 2026-10-03*, running v1.12.2: `dev-github-token` gets `400`); a personal access
  token that is none of those has no GitHub MCP server. The key of an App is the coder's alone: the server's container
  has no key, no token and no Secret.
* **A deployment must run it.** The sidecar is a second process of the pod: with nothing at `GITHUB_MCP_URL` the
  coder stops at startup with exit 69 (the sidecar may be starting; a supervisor retries), and never in the middle of a
  run. The chart runs it as a native sidecar (an init container with `restartPolicy: Always`) on the roles that run
  workers; `compose.yaml` runs it beside the `coder` service in the same network namespace; a control plane connects
  nothing. `GITHUB_HOST` is the server's own variable for GitHub Enterprise (the chart's `githubMcp.host`; it has to be
  the first of `ALLOWED_REPO_HOSTS`, which nothing can check across containers). The image pins the binary by tag
  and digest (v1.12.2) and its build and the container smoke test list its tools over stdio, with no credential at all
  (the server lists tools without calling GitHub, *verified*).
* **Development and the e2e read a mock.** The compose file mounts `dev/coder-agent/mcp.json` over the folder's
  `mcp.json` (the same eleven tools from `mock-github-mcp`, a WireMock of the server's streamable HTTP endpoint, which lists the server's twelve, `get_me` too, over
  plain `http`, with `MCP_ALLOW_INSECURE=true` and `GITHUB_MCP_URL=http://mock-github-mcp:8080`, and no credential in
  the file). The default script of `mock-coder` reads `github__list_branches` of `local/sandbox` right after
  `prepare_workspace`, and `dev/coder-e2e.sh` asserts the mock saw `initialize`, `tools/list` (with the placeholder) and
  exactly one such call, that every `tools/call` carried the coder's own credentials (the token, or the installation
  token of the App), and that the model was given the answer.

```mermaid
sequenceDiagram
  participant P as the coder process (worker)
  participant B as GitHubReadBearer
  participant C as the coder's credentials
  participant S as github-mcp-server http (sidecar, no credential)
  participant G as GitHub
  participant M as the model
  P->>P: the file's github server is at GITHUB_MCP_URL, with no Authorization header? (else exit 78)
  P->>B: for_listing
  B-->>P: ghs_adam_listing_only
  P->>S: initialize, tools/list (that bearer): no request to GitHub
  S-->>P: 25 tools (read-only, four toolsets): the eleven of the allow-list must all be there
  Note over P,S: serving: the model is offered the eleven as github__<name>
  M->>P: github__list_branches {owner, repo}
  P->>B: for_call("list_branches", arguments)
  B->>C: token_for(https://host/owner/repo)
  alt refused (the host is not allowed)
    C-->>B: error
    B-->>P: an error result for the model, nothing is sent
  else a token (registered with the redactor)
    C-->>B: token
    B-->>P: token
    P->>S: initialize, tools/call (Authorization: Bearer token), close
    S->>G: REST or GraphQL, with that token
    G-->>S: the answer
    S-->>P: the result (an error result is the model's to read), scrubbed of the token
    P-->>M: the tool result
  end
```

### Secrets in output

Text from things this process does not control (a command's output in an
error, a check's output, a provider's error body) reaches
clients as run errors, events and tool results. A `Redactor` built from the
configuration replaces the *values* of `MODEL_API_KEY`, `GITHUB_TOKEN` or the App's private key (the PEM and its
Base64 body), each only where the role holds them, every
`A2A_BEARER_TOKENS` entry and the `DATABASE_URL` password (and their Base64
forms), and every installation token an App mints, from the moment it is minted (the redactor is shared, and
the credentials add each token they hand out, up to 16 at a time), with the redaction marker (`[redacted: secret removed, do not reuse]`) in tool results and errors, in the
checks' progress lines, in the `checks` artifact's findings and summary, in the agent's final
failure message, and in the process's own `adam-coder failed` log line.
In what the model reads back as code (a tool's result, a kept output, a file an artifact carries, a step's input and output, a JSON string value) a value that is also an ordinary word is replaced where it stands as a value (a DSN's user and password, `password=…`) and kept where it is an identifier (`fn postgres_handler`, `my_postgres_pool`); a failure text, a tool error and the streaming closure that keeps long outputs replace every occurrence, because they are free text and a cut may not depend on where a text starts. A failed step's error crosses one boundary (`boundary_error` in
`src/agent.rs`): its whole cause chain is flattened into the message, scrubbed,
and cut to `MAX_FAILURE_TEXT` (2048 bytes, ` [truncated]` appended) *after*
scrubbing, so a secret on the cut cannot leave its front half. The retry hint
survives; the `source` does not. It is exact-value replacement, not a detector: a secret that
was transformed (hashed, split) is not found, and values shorter than 4
characters are not registered. The same redactor scrubs the input and the output of every tool-call step
(`Redactor::step_io()`).

SIGTERM stops accepting connections and lets in-flight steps finish and commit
(see [Roles](#roles) for what stops in which order); a step cut short by a hard kill
is taken over by the next start when its lease expires. Logs are JSON on stdout
(`RUST_LOG` filters; unset, the filter is `info,rmcp=warn`. **Keep `rmcp` at `warn` or above in any log that leaves the process:** `rmcp` logs each tool result it receives at `debug`, and the answer of `request_upload` is a presigned URL, the bucket's only credential for that upload. Setting `RUST_LOG=debug` or `rmcp=debug` puts it in the log. Why the default has it: the MCP client library logs a whole `peer_info` at INFO, then "task cancelled" and "serve finished", each time the thread-tools endpoint is connected (once per grant, again after the 60 s `LISTING_TTL`, and on every call). Setting `RUST_LOG` replaces the default whole). The startup line prints the configuration with the gateway (`MODEL_BASE_URL`), the GitHub API and MCP addresses and `PUBLIC_URL` as scheme and host only, the database URL as `[REDACTED]`: a deployment keeps them in secrets.

Deployment: `docker/coder/Dockerfile` and the chart in `deploy/coder/`.

## Export

`adam-coder export` writes the coder's runs as training records, one JSON Lines record per run
([ADR 0087](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md), the record is
[`adam-export`](../../crates/adam-export/README.md)'s). It serves nothing: no A2A server, no worker, no janitor, no
schedule, no MCP server. Without `export` as its first argument the binary serves, as before.

```sh
DATABASE_URL=postgres://... EXPORT_PSEUDONYM_KEY=... \
  adam-coder export --require lang=rust --require dep=axum --out runs.jsonl
```

| Flag | What |
|---|---|
| `--agent NAME` | `coder`, or a subagent as `coder/<name>` (repeatable). Default: every agent it registers |
| `--status done\|failed\|all` | which runs: `done` (default), `failed`, or `all` (every status, unfinished runs included) |
| `--require KIND=VALUE` | a facet every record must have, `lang=rust`, `dep=cratestack` (repeatable: all of them) |
| `--since RFC3339`, `--until RFC3339` | only runs last updated at or after, and before, an instant |
| `--include-compacted` | keep runs whose history a compaction replaced (with `--samples turn` they are kept anyway) |
| `--verified-only` | keep only runs that delivered a pull request whose head was verified (every one, when it opened several) |
| `--include-reasoning` | keep the reasoning text a run kept |
| `--samples run\|turn` | one record per run (`run`, the default), or one per assistant turn since the run's last compaction (`turn`): the request of that model call, its answer last, `train_on: "last"` and a `sample` field |
| `--max-tokens N` | leave out a record over `N` estimated tokens (characters / 4), whole, never cut (counted as `over_budget`) |
| `--out PATH` | write to `PATH` (created or truncated, mode `0600`) instead of standard output |
| `--help` | the usage, on standard output |

It reads `DATABASE_URL`, `ADAM_AGENT_DIR` (unset: the embedded files), `ADAM_EXTRA_MCP_FILE` when set, and
`EXPORT_PSEUDONYM_KEY`: the key of the pseudonymous ids, read as bytes (set and empty: exit 78; unset: a random key,
said in the log, so the ids link to nothing else). No model, GitHub or A2A variable is needed. The runtime registers
the starters a control plane registers (`CoderStarter` and each subagent's), which is what joins a run's transcript.

Every string is scrubbed by the coder's `Redactor`: `Redactor::from_config` when the environment also reads as a
serving configuration (the model key, the GitHub token or App key, the A2A tokens), else the password of
`DATABASE_URL`; and in both cases the value of every variable named like a secret and of every variable the agent's
`mcp.json` reads (`src/export.rs`). The log is on standard error, and the summary is its one `export finished` line
(`seen`, `written`, `filtered`, `not_a_conversation`, `unreadable`, `over_budget`, `turns_lost_to_compaction`,
`inexact`). Exit codes: 0, 64 for a wrong command line,
otherwise as below (78 configuration, files or an unknown `--agent`, 69 a store that is down, 71 an `--out` that
cannot be created). `--current-tools` (attach the agent's current prompt and tools) is not available yet: it is a
usage error (64), and a record says `tools_source: "none"`.

**The outcome a record carries** (ADR 0087, slice E4). The `checks` and `pull_request` artifacts above are the
exporter's outcome contract (`adam_export::CHECKS_ARTIFACT`, `adam_export::PULL_REQUEST_ARTIFACT`, both
`application/json`): a record's `outcome.pull_requests` is each pull request the run reported, `{number, repository,
verified}` as last reported, the repository a pseudonym and the URL and commit left out, and `outcome.checks` is
`{passed, reports, failed}` over its `checks` verdicts. `--verified-only` keeps the runs whose every pull request is
`verified`. The coder's tests read its own artifacts through `adam_export::pull_requests_of` and `checks_of`
(`tests/tools.rs` `open_pull_request_needs_a_push_and_green_checks_and_is_idempotent`,
`commit_and_push_opens_the_pull_request_in_the_same_call`, `a_commit_and_push_with_pull_request_refuses_red_or_stale_checks`,
`a_pull_request_opens_for_a_failure_the_base_has_too`; `src/tools/checks.rs` `the_artifact_is_the_export_contract`).

## Errors

The library errors it composes are classified (see
[`adam-error`](../../crates/adam-error/README.md)); this crate adds `ConfigError`
(`Invalid`: the same environment never works; it lists every problem and never
a secret). A component of the process that stops while still needed (the server
or the workers) is an `adam_host::HostError`, which names the component and is
`Internal`.

A failure ends the process with one structured log line, `adam-coder failed`
(JSON on stdout, fields `error`, the whole scrubbed cause chain, and `code`),
and nothing on stderr. The exit code (`src/exit.rs`, `exit_code`) comes from
walking the `anyhow` chain from the outside in and taking the first match (the walk is
`adam_service::exit_code_with`, which knows the errors of the service; `src/exit.rs` adds the coder's own, a
workspace, the agent files and their assembly):

| Exit code | Meaning | Root cause |
|---|---|---|
| 0 | clean shutdown after SIGTERM or Ctrl-C | not an error |
| 78 (`EX_CONFIG`) | configuration; do not restart | `ConfigError`, or an `Invalid` `StoreError`, `OpenAiConfigError`, `WorkspaceError` or `RuntimeError` |
| 69 (`EX_UNAVAILABLE`) | a dependency is unreachable; restart later | a `Transient`, `RateLimited` or `Conflict` one of those, such as Postgres at boot |
| 71 (`EX_OSERR`) | the OS refused something | an `io::Error` with no typed error above it: a listener that cannot bind |
| 70 (`EX_SOFTWARE`) | internal | `HostError` (a component stopped, panicked or ended before shutdown, whatever its own cause), a panicked task, or a `Corrupt` or `Internal` typed error (including `OpenAiConfigError::Client`) |
| 1 | anything else | for example `NotFound`, `Rejected`, `Unauthenticated` (a bad `GITHUB_TOKEN`, or a refused App) or an untyped error |

The typed errors it looks for are `StoreError`, `OpenAiConfigError`,
`WorkspaceError`, `RuntimeError`, `HostError`, `AgentFilesError` and the assembly's (including an MCP server
that is down: 69). Because the walk goes
outside in, an unreachable Postgres is 69 although an `io::Error` is at the
bottom of its chain. The values are BSD `sysexits.h`'s, *unverified* (from
memory).

At run time, tool failures are flattened once where they cross to the model:
a `WorkspaceError` or `AcpError` becomes `ToolError::Transient` when
`is_retryable()` and `ToolError::Permanent` otherwise, with the chain printed
once (`adam_error::report`) and then scrubbed.

## Tests

Everything is offline (`cargo test -p adam-coder`; with
`ADAM_TEST_POSTGRES_URL` set the Postgres variants run too, each case in a
database of its own, so the role needs `CREATEDB`):

* **Export** (`src/export.rs`: `only_a_first_argument_export_is_the_subcommand`, `the_export_parses_the_contract_s_flags`,
  `without_a_serving_configuration_the_scrub_knows_the_named_secrets`, `with_a_serving_configuration_the_scrub_knows_its_secrets_too`;
  `tests/binary.rs` `export_over_an_empty_store_writes_nothing_and_exits_0`: only `DATABASE_URL`, a fresh SQLite file,
  exit 0 with nothing on stdout, the summary and the random key said on stderr, an unknown `--agent` 78,
  `--current-tools` 64). The parser itself is tested in `adam-service`.
* **The subscriber** is `adam_otel::init`; its two cases (no endpoint builds nothing; one reaches a loopback
  collector) are tested in [`adam-otel`](../../crates/adam-otel/README.md), once for every binary.
* **Language servers** (`tests/language_servers.rs`, real processes of the scripted server `adam-lsp-script`; `tests/real_language_servers.rs`, gated):
  no server on `PATH` (nothing started, the program named), diagnostics pushed and pulled and only errors and warnings, UTF-16 and UTF-8 columns,
  a secret in a diagnostic and in stderr, indexing past `wait` (a partial result, then the same pid answers), a crash (the scrubbed stderr tail, then a new
  server), a request nobody answers, framing that is not framing, a message over 16 MiB, a location outside the slot and in another slot, 100,000
  references (cut at 2,000, paged), `edit_file` then diagnostics (the server holds the new text), watched files, `workspace/applyEdit` refused, a reference
  and a run at tier `plan` (settings that write nothing; a server that writes is put back and stopped; tier `edits` gets a full server), the bound of
  servers (also under two concurrent starts), a call dropped mid-write of a 3.6 MiB file, a server whose output stops being messages, a start that is dropped
  or ends after its run stopped, diagnostics under another spelling of the file's address and a server that publishes nothing, and each stop point (idle, park, the end of the run,
  a cancelled run reached by the sweep, `use_repository_environment`, the worker's stop, a dropped registry) with a server that has a child and a grandchild,
  asserted by pid; the six of ADR 0091 (each file reaches its own server with its production launch line, `languageId` and the slot's root;
  a Dockerfile by its name and not by its directory's; clangd's and taplo's markers; the YAML, TOML and JSON servers told to fetch no schema,
  and the JSON server's `vscode/content` refused; a missing one answered as not installed); `tests/tool_specs.rs` (three specs, seven paged tools), `time_limits.rs`, `tiers.rs`, `config.rs` (three settings, exit 78),
* **Commands that keep running** (`tests/background.rs`, real processes with short lifetimes and sweeps through the settings;
  `tests/janitor.rs`): `start_read_stop_locally` (3,000 lines then `sleep 600`: pages 1 and 2001, the
  running line, the same bytes twice, stop, `[end: 3000 lines]`), `a_command_that_ends_inside_the_wait_gives_the_result_of_run`,
  `a_start_run_again_with_the_same_call_starts_one_process`, `a_replay_in_another_process_kills_the_old_one_and_starts_again`,
  `a_restarted_worker_says_gone_and_kills_by_exec_id`, `a_pod_command_is_stopped_through_adam_exec_kill`, and, with a second
  `ToolEnv` over the same volume as a second worker, `a_fresh_record_of_another_worker_is_listed_running_and_survives_a_start`,
  `a_stop_from_another_worker_stops_the_command_within_a_sweep`, `a_park_stepped_by_another_worker_stops_the_command_within_a_sweep`,
  `a_stale_record_is_gone_and_its_whole_group_is_killed`, `a_replayed_start_on_another_worker_starts_no_second_process`,
  `the_limit_counts_the_commands_other_workers_run`, `a_beat_does_not_erase_a_stop_request`; the stops use a command with a child and
  a grandchild and assert by pid that each is gone,
  `output_is_scrubbed_before_it_is_written` (a secret of three lines split across two reads, nothing of it on the volume at any time),
  `output_stops_at_the_cap`, `the_lifetime_ends_it`, `more_than_the_maximum_is_refused`, `a_finished_root_run_stops_its_commands`,
  `a_park_on_the_person_stops_the_commands`, `a_park_until_woken_stops_the_commands`, `a_cancelled_run_is_reached_by_the_sweep`,
  `three_identical_reads_of_a_quiet_command_are_refused`, `git_changes_of_a_background_command_are_reported_at_stop`, and in
  `tests/janitor.rs` `the_sweep_stops_background_commands_before_release`. A kind scenario (a development server in a run pod,
  `curl localhost:PORT` from `run_command`, a second repository stopping it) is **not** written: only CI with a cluster could prove it.
* The git sandbox, with a real `adam-git-sandbox` process (built by the test): `src/tools/gitcli.rs`
  (`sandboxed_tests`) asks the questions the tools ask (`working_tree_id`, `status_text`, `head_sha`, `repo_state`,
  `commits_ahead`) of a scratch project whose configuration runs a program as a clean filter and of a worktree: the program runs under
  the server and reads the server's environment and not the coder's, the commands are in the server's log, the copy of the index is
  made in `staging/private/` and removed, and with the sandbox gone the answers are unknown and the program did not run here;
  `crates/adam-code-tools/src/files.rs` (`apply_sandbox_tests`) applies a patch through it (its input crosses; a patch that does not apply is git's
  verdict); `src/config.rs` and `src/repos.rs` read `GIT_SANDBOX_SOCKET` (absolute, blank is unset) and hand it to the workspaces.

* `tests/references.rs` (ADR 0044 slice 13): the read tools in a reference (the first read, under `plan`, checks it out;
  it is detached; it grants nothing), a reference is never the default slot, **every tool of `coder_tools` that writes refuses a
  reference and leaves its files and `HEAD` as they were** (the list comes from the registered tools and `slot_use`), `run_command`
  in a reference undoes a change, the system prompt names the references and keeps its prefix, and a repository's own reference:
  listed and not fetched, asked about through a real agent on a `Runtime` with a form that says where it came from, a no that fetches
  nothing, a yes that fetches over a real `git http-backend` and only lets the file tools read it, an address the workspace
  refuses refused before anyone is asked.
* `tests/hearing.rs` (what the coder takes from the person's words, through a real `CoderAgent` on a `Runtime`): the repositories
  they named, a form whose ids and values are forged naming nothing, what they type into one counting, the bare names, and what
  a task that continues another inherits (the pushed commits, the pull requests opened red, the commits whose checks passed, the questions asked as text), an
  `ask_user` that failed with the model's own words in its error naming nothing, **a typed question left as the model prefilled
  it naming nothing** (the page trimming, upper-casing or adding what is not visible), one the person edited counting, a default
  with an invisible character refused, **an answer to an earlier form that is not the answer to the one that waits**, and **a
  form the model drew with the question id `consent` granting nothing while `request_repository` waits** (and the tool's own
  form granting), and **an asked coder** (the message's thread-tools grant names `ask:1`): `request_repository` asks nobody, the
  run does not park, while with the thread's own agent the same call parks and the label is a yes; and **once an asked agent
  wrote, no words are a consent in the run**: its yes label answering the question a person was asked grants nothing, neither
  then nor after the thread's own agent writes next; and **an asked coder hears the person only through the words the orchestrator
  carries** (`person.said` beside the grant): the repositories they name are named and what only the ask's text names is not,
  `request_repository` for the latter asking nobody; an ask without the member naming nothing; the asking model's answer to
  `ask_user` naming nothing; and what the person named before the run was asked staying named. Unit tests: `src/tools/named.rs` (`typed_by_the_person`, with and without the defaults of the question),
  `src/tools/notes.rs` (the bare names), `src/tools/consent.rs` (the surface of an answer, the merge question, the merge
  answer) and `src/agent.rs` (`person_sayings`: an error is no answer, an answer is paired with its call's defaults only on its
  own surface, a message that waited behind an owed result is `Deferred`; `consents_in`: a stranger's form is no consent for the
  call that waits, a merge is agreed to by its own form alone, the typed yes label grants nothing in a run another agent
  started, also behind a message for the thread's own agent; `asked_by_an_agent_now`: the context or any waiting message that
  says; `carried_sayings`: the newest message that carries the person's words, `null` taking them away, a read message and a
  child's end passed over, the ask's text never read).
* `tests/tiers.rs` (the access tiers): the tools the model is **shown** on a turn per tier (a real `Runtime`, a scripted model), the
  tier noted from the message and said to the model, a task that continues another starting at the default, a model that calls a
  tool above the tier anyway (the host is never asked, the refusal names the tier it needs), every tool checking the root run's
  notes when called (a subagent's `ToolCtx` included), `merge_pull_request` against the wiremock GitHub (the method, the `sha` of
  the head it read, the branch deleted) and GitHub's `405`, `409` and `403` reported in its words with their class, only a
  repository the person named being deleted or renamed, the `confirm` guard of the deletion, a rename that grants
  the new address, a repeated rename or deletion being the same answer, `create_repository` on by default for a GitHub App (the
  fixture's credentials `acting_for` accounts), a list still restricting, a token creating nothing, `bypass` asking no question
  and `auto` asking, the consent form of `request_repository` per tier and bare name (a bare name is a standalone word of the newest
  message, never a fragment of a URL), **Path A** (the conversation's own pull request merged with no question; a branch somebody
  pushed to since, and a fork's branch of the same name, are another's), **Path B** (any other pull request put to the person in the
  tool's own form, and merged only on the yes to that question: not another commit, method or red state, not words, and a later
  "not now" taking it away), **the red-checks override** (asked as red, a yes to the green question not covering it, no override
  for a pull request that was not opened red, running checks always waited for), **`bypass`** (no question, the same checks),
  **the run level** (the tool asks and the next call merges on the yes to its form; "not now" merges nothing and the next call asks
  again; an answer on another surface, words, and a form the model drew with the same question and option merge nothing),
  **one test for each refusal of a merge** (checks that failed, still run or never ran, a head that moved after the checks,
  another host, a repository that moved, the tier checked in the tool's own body and the cap above the tier),
  **which layer refuses** (the source before the tool's body runs; a message that lowers the tier refusing the next call; a
  subagent's MCP tool held to the root's notes), **one whole task with no hand-written notes** (`commit_and_push`,
  `open_pull_request` and `merge_pull_request` against the wiremock GitHub, the merge allowed by the commit the tools noted and
  sent with the `sha` the host reported), and the coder's own backend (a bad tier is `InvalidParams`, the tier is said on
  the task, the card lists the tiers up to the cap, `bypass` is refused by default), and **a run another agent started**
  (`request_repository`, `create_repository` and Path B of `merge_pull_request` refuse without asking, for `ask:1` and for an
  unreadable grant; Path A and `bypass` unchanged; with `main` each asks). Unit tests: `src/tier.rs` (the tier of a
  context, the table of `needs`, what the source holds back and says), `src/agent.rs` (`tier_tests`: the newest waiting message
  wins, a read message and a finish notice do not, a continuing task does not inherit) and `src/tools/mod.rs` (`grant_tests`: a
  bare name per tier, one owner, two owners, none, the words of a message).
* `tests/e2e.rs`: a real A2A client and server, the scripted `MockModel`, a
  local bare git repository as the remote,
  and a wiremock GitHub. **Every case runs once per store** (`memory::*`, and
  `postgres::*` when the variable is set): the happy path (working, progress,
  checks, artifacts (`checks`, the `checks` bound to the pushed commit, `branch`, `pull_request`), completed, branch on the remote, PR request at the mock),
  the `input-required` round trip, a plain-text reply that asks (the
  owner's "Hi": `input-required` with the text as the question, the answer reaches the
  model and the run goes on to a pull request; no text at all; checks then text;
  a message in the context of a parked run continues it; cancel while parked), an invented
  repository refused and the model sent to `ask_user`, a repository quoted in `untrusted` findings not
  named while the one in the `request` fence is, an empty stop after work asking what to do next, a turn cut at the output limit while thinking continued (never
  a question to the person) and failing with `output limit reached while thinking` past the bound, red checks
  with cycles left then text (a question, not a failure), red checks N times (failed, findings, no PR),
  the explicit-acceptance path, ownership, the wrong bearer token (401 at the
  coder's own router; card and `/healthz` open), five crash points (inside
  `run_checks`, inside `commit_and_push`, after it was journaled, inside
  `open_pull_request`, inside `write_file`) with a second worker taking
  over: one commit, one push, one pull request, one `checks` artifact per
  commit (the one bound to the pushed commit is emitted once), the same worktree; a history that holds a `delegate_to_opencode` call (an upgrade in flight) replays and the owed call gets the unknown-tool answer;
  two concurrent tasks on one repository (two branches,
  two pull requests); a GitHub 401 (run fails and names `GITHUB_TOKEN`, or the `GITHUB_APP_*` variables when the coder is an App
  installation); an App installation token that is minted, used for every call to the repositories' API and never
  echoed (a tool result that quotes it is scrubbed).
  Asking with choices, over A2A with the screen's real catalog (a copy of the web's, in
  `adam-ui`'s fixtures): three questions as one form (`input-required` with the question as text and one
  `application/a2ui+json` part, a Choices of db, auth and deploy under the screen's `catalogId`), the person's
  A2UI action as the answer, the model's next words and the run going on to the end; the catalog read again
  over a fake thread-tools endpoint when the message only names its digest, and the tools of that endpoint offered
  to the model and called; a screen the coder cannot read (no inline catalog, no grant) getting the options as
  text, with no A2UI part. An asked coder (a grant whose token names `ask:1`, the person's words beside it, no catalog):
  `request_repository` asks nobody, the task is never `input-required` and completes, the repository the person's words name
  is named and the one only the ask's text names is not, and `vymalo.caller` and `vymalo.person` are in the run's context.
* `tests/binary.rs`: the `adam-coder` binary as a process. All problems of a
  bad configuration reported together with exit 78 (`DEVCONTAINER_RUNTIME=podman` among them, with a message naming ADR 0052);
  `tests/no_podman.rs` checks the removed variables are ignored, the crate and the tool are gone, and the image carries neither
  tool; the three removed OpenCode variables are logged once each, by name; Postgres unreachable at boot
  (a clear "connecting to Postgres: ..." chain in exactly one `adam-coder failed`
  line, exit 69, nothing on stderr, no password, no panic; deadpool retries the
  connection for its 30 s create timeout first); with Postgres: the card and
  `/healthz`, a clean exit 0 on SIGTERM, `MAX_PARALLEL_TOOL_CALLS` at 1 and at 2 read in the model's request (the
  `after_previous` property and sentence absent and present), and
  SIGTERM in the middle of a check (the process waits for the step,
  commits it, exits 0; a second process over the same database and workspace
  finishes the run with one commit, one push and one pull request). The last
  one runs the whole binary against a wiremock model (`/responses`) and
  a wiremock GitHub reached through `GITHUB_API_URL`, under the production
  repository policy. Roles: an unknown `ROLE` (exit 78, names the variable and the accepted
  values); the variables each role is missing (exit 78); a `worker` that starts without
  `A2A_BEARER_TOKENS` and `PUBLIC_URL`, answers `/healthz` and 404 to everything A2A, and
  creates its workspace root; a `control-plane` that starts with **no model, GitHub or
  workspace variables**, serves A2A and never creates the workspace root; and **a control
  plane and a worker as two processes over one database**: the control plane is given no model
  or GitHub configuration and its log shows none; the task is sent to it before the worker
  exists and waits unclaimed (the model is not asked, the run's version does not move), then the worker starts, steps it to a
  branch and a pull request, and the control plane's stream reports the artifacts and
  `completed`, and a `working` update carrying the text of the worker's progress line (an update of
  its `prepare_workspace` step, `preparing a worktree of ...`), which exists only as a live event and so proves events
  crossed the two processes over `NOTIFY`. Both processes log `listening for notifications`.
* **A repository of its own, on request** ([above](#a-repository-of-its-own-on-request)). `tests/tools.rs`:
  off by default and for an owner the deployment does not name (the list is in the message), invalid names and
  descriptions refused, an owner in another case is the same owner; the person is asked first with the tool's own
  question (private and empty, the description quoted on one line, the options in the text where no screen was
  announced) and nothing is created; a yes to the private repository is no yes to a public one; after a yes the
  repository is created empty and private with the description, granted by the key of its clone URL, recorded, and a
  repeat (in other letters) is the same result and creates nothing, and a scratch project then goes into it; a no is
  remembered and nothing is created; a name that exists and was not made by the run is left alone and grants nothing;
  a user owner needs credentials that are that user, an installation's are refused **before** the person is asked,
  another person's account too; a clone URL the workspace may not use is an error that grants nothing; a repository
  that git can only reach after a moment is waited for. `src/agent.rs` (unit): a yes is for `owner/name` and its
  visibility, a yes to creating grants nothing by itself, and the tool's own results ("Created ...", "already
  granted") are neither an answer nor the person's words. `tests/e2e.rs` (per store): scratch, the person asks for a
  repository, the coder asks (nothing created while it waits), the yes, the creation (once, private, with the
  description), the publication behind the gate and the pull request; and a no that creates nothing.
  `src/config.rs` (unit): `CREATE_REPO_OWNERS` is a list, lowercased, empty means off, and a bad entry is a configuration
  error. `crates/adam-workspace` has the host side: the request shape, `422`, `403`, the owner's kind and the login
  (`None` for an installation token). `dev/coder-e2e.sh` (`SCENARIO=create-repo`, `ANSWER=yes` and `no`) runs it all
  through the stack.
* **Another repository, only with the person's yes** ([above](#another-repository-only-with-the-persons-yes)).
  `src/agent.rs` (unit): a yes is a consent for the repository of *that call's* argument whatever the answer says
  (the form's `- consent: yes`, or, for a question that went out as text, the option's label); an explicit no on the form is a
  recorded refusal, and anything else (`wait`, `?`, `yes please`, a bare `yes`, `yes, add acme/other`, a form that picked
  nothing) records nothing, also while the run is parked on the question (so it can be asked again); a "yes" to what the
  model asked beside the tool, and a typed line in the shape of a form's answer, grant nothing; an `ask_user` the model wrote, a tool's result, an error result of the
  tool and a call whose argument is no repository grant nothing and name nothing; the pairing holds when a provider
  sends `call_0` again; an answer in the inbox while the run is parked on the question is recorded (and a finished-child
  notice, or a run parked on another tool, records none); recording the same consents again changes nothing, an
  explicit no is kept and the same id for another repository is another consent. `src/tools/consent.rs` (unit): what a yes
  is, the reason cut at 300 characters and made one line, the question's two options. `tests/e2e.rs` (per store):
  the second repository is not fetched while the question waits, the question names it, quotes the reason and
  carries a form with a yes and a no, a yes picked on the form lets `prepare_workspace` add it and the notes say
  so; a `no` adds nothing, the refusal points back to the tool, asking again is refused and nothing was ever
  fetched; a `wait` adds nothing and records nothing, and the tool asks the same question again; a yes to a question the model wrote with `ask_user` grants nothing. `tests/tool_specs.rs` pins the
  tool's spec and that it is one of the two tools that ask the person. `dev/coder-e2e.sh` (`SCENARIO=second-repo`,
  with `ANSWER=yes` and `ANSWER=no`) runs the chain through the stack.
* **GitHub over MCP** ([above](#github-over-mcp-read-only)). `src/github_mcp.rs` (unit): the owner and repository of a
  call choose the credentials asked for, on the configured host, for every tool that takes them, and a name that is not
  a URL component never reaches a URL; a search names its account with `repo:`, `org:` or `user:` (negated qualifiers
  and quoted phrases are not read, two owners are two accounts); a token and a pinned installation serve every call
  (a search with no account, two accounts, `get_me` for a folder that lists it), a bearer for another host than its credentials refuses; what the
  credentials say reaches the call typed (a refusal for the model, a transient failure retried, no token in either); for
  an App by owner (`a_search_with_no_or_several_accounts_is_refused_without_a_pin`, `get_me_is_refused_for_an_app_without_a_pin`)
  a search with no account or several, a call with an owner that is no login, and `get_me` are refused, the credentials
  are not asked, and one account is served from its own installation.
  `tests/agent_files.rs`: the shipped `mcp.json` is the GitHub server over http at `127.0.0.1:8082` with exactly the
  eleven reads (none starts with a verb that writes) and **no credential of any kind** (no header, no `env`, no
  `${VAR}`); the embedded files bound to another origin are refused (`Invalid`), and at their own with nothing
  listening are `Transient`. `tests/binary.rs`: the worker on the embedded files stops with 78 when `GITHUB_MCP_URL`
  is another origin than the file's (naming the server and the variable) and with 69 when nothing listens, never with
  a credential; and, with `ADAM_TEST_GITHUB_MCP_SERVER` set to a `github-mcp-server` (CI copies it out of the image
  the Dockerfile pins; the case skips itself without it, and without Postgres), the whole binary connects the **real**
  server in `http` mode, run as the chart runs it with no credential and no environment, on a free port: the mock
  GitHub has received **zero** requests when the coder is ready (the listing uses the placeholder), the model is
  offered the eleven tools in order after the coder's own and none that writes, and two `github__list_branches`
  calls reach the mock carrying the coder's credentials of that call (the token; or the pinned
  installation's token, minted once for both), never the placeholder, and no secret is in a log. A third mode is an
  App by owner: `list_branches` for `acme` and for `other` are two lookups, two mints and two calls, each with its own
  owner's token; an account the App is not installed on is an error result naming the App and the owner, an owner off the
  list one naming `GITHUB_APP_OWNERS`, and a search that names no account is an error result, none of the three
  reaching the server or GitHub, and nothing is looked up for the owner that is off the list. The other tests of
  those two files use the shipped folder without its `mcp.json` (`common::plain_folder`), since a test would have to
  run the sidecar; `adam-mcp`'s `wiremock_compose` connects `mock-github-mcp`; `dev/coder-e2e.sh`,
  `docker/coder/test/*.sh` and `deploy/coder/tests/render-check.sh` check the stack, the image and the chart.
* `tests/agent_files.rs`: the prompt, limits and card in `agent/instructions.md`, against the Rust they replaced and
  against the instruction snapshot. `the_prompt_carries_the_rules_the_code_relies_on` runs on the assembled prompt;
  `the_prompt_gives_the_agent_a_name_and_asks_for_plain_words` pins what #55 added (the persona lines first, the
  greeting rule, the plain-words answer, what it cannot do, no tool list); the prompt equals
  `tests/fixtures/agent/prompt.txt` (the **instruction snapshot**: it began as the old Rust constant, and #55 is its
  first deliberate change) for several limits, with `{{display_name}}` as `Adam`, but for its final newline, which the
  loader drops from every body; the turns, the tool calls, the tool order and the model alias are the old ones, and the cap is
  the 128,000 fallback since the coder's file sets none (ADR 0064); a run through a runtime on a `MockModel` sends
  the old system prompt and tools, and `max_output_tokens` 128,000, and
  journals the old step names (`model:0`, `tool:<call id>`, so a run journaled before replays); the assembly's
  card equals `agent_card`. A model alias the assembly refuses (empty, whitespace) is an error from `try_new`.
  The card is also pinned by a unit test in `src/app.rs` against `tests/fixtures/agent/card.json`, the card as the
  Rust literal built it.
  The second half runs the coder on **a copy of the shipped `agent/` in a temp dir** (`ADAM_AGENT_DIR`'s folder,
  `AgentFiles::load`): it assembles to the embedded agent (same digest, same `AgentInfo`, same card); **editing
  `instructions.md` changes the system prompt the model is sent** (and the limit is still the process's); the card
  comes from the folder; a folder named `other` is refused naming `name: coder`; a folder without
  `max_check_cycles` and one with a tool the coder does not have fail at assembly naming them; `tools:` narrows
  the tools; and a `subagents/reviewer.md` is registered as `coder/reviewer`, called by the model, run as a child
  run and its text comes back to the coder; **`a_greeting_gets_a_greeting_and_the_folder_changes_what_it_says`** runs
  "hi" through a runtime on a model scripted by the prompt itself (it greets from the two persona lines): the run waits
  with the greeting as its question, no tool ran, and a folder with another `display_name` and summary changes the
  answer; `the_display_name_var_is_the_name_in_the_prompt` renames the prompt. The unit tests of `src/files.rs` (a missing folder, every diagnostic
  of a broken one in the message once, another name, warnings), `src/config.rs` (`ADAM_AGENT_DIR` read by every role,
  must be a directory, reported with the other problems) and `src/exit.rs` (78 for the files and their assembly)
  cover the rest (the exit-code walk, the shared configuration, the roles' components and the Postgres-backed `serve`
  are tested in [`adam-service`](../../crates/adam-service/README.md#tests); here only what the coder adds). In `tests/binary.rs`: a missing folder (exit 78, names the variable), a folder with two broken
  subagents (exit 78 for every role, before anything connects, both findings as `path:line` in the one failure line),
  another agent's name, a worker whose folder cannot be assembled (exit 78, names the var; Postgres), a control
  plane serving the card of the folder with the `agent files` line and the warning logged (Postgres), and the
  embedded copy logged as `source=embedded`.
* A slot swapped between the check and the use (vymalo/another-adam-rs#125): `files.rs` (`swap_tests`: `read_file`, `write_file` and
  `edit_file`, each with the slot and with a directory below it swapped for a link to another run's files at the checkpoint
  between the check and the use, and a bounded flip-flop of the slot while files are written), `share.rs` (`share_file`, both swaps),
  `gitcli.rs` (the `.git` file and a scratch project's `info/exclude` put back after the slot was swapped, and `git` not started on a
  slot replaced after the check). The tests use `adam_workspace::safe_fs::race` (the `test-util` feature of `adam-workspace`, which the
  crate enables for its own tests); the seam does nothing in the binary.
* `src/tools/find.rs` (unit; each runs against a real `git init` directory) and `tests/tools.rs`
  (`the_look_around_tools_page_find_and_search_inside_the_worktree`; the byte-aware pages, the escaped names, the glob that cannot be compiled,
  the caps (each lowered by a test) and the secret that a search cannot find are tests of `find.rs`; `gitcli.rs` `list_tests` the unsorted set, a `.GIT`,
  a name that is not UTF-8 and the streamed cap): `list_files` (sorted by bytes, `/` and `@`, no `.git`),
  `find_files` (ignored files left out, `*` does not cross `/`), `search_files` (sorted `path:line:text`, `literal`, `(a+)+$` over 1 MiB in under
  a second, a pattern over 1000 bytes or a compiled size over 1 MiB refused, a symlink out of the slot not searched, files over 4 MiB counted),
  the paths outside the slot refused, **git unavailable fails closed**, and a timeout is an error that stops the blocking work;
  `files.rs` `swap_tests` `search_does_not_follow_a_slot_swapped_after_the_check`.
* `src/tools/files.rs` (unit), `crates/adam-code-tools/src/files.rs` (unit: the read tools' paging, `read_files`' pages and
  closest paths, the writes and the edits, the paths and modes `apply_patch` reads from git, moved there with them), `tests/write_results.rs` (the exact answer of
  `write_file`, `edit_file` and `apply_patch`, with the note of a published scratch project, and the check epoch each moves)
  and `tests/tools.rs`: the file tools. `confine`'s cases (`../`, an absolute path, `.git/x` and `.GIT/x`, a symlink to a
  file outside, a symlinked directory outside, a write through a symlink that stays inside, a link into `.git`, a
  directory and a file in the wrong place) are `adam-code-tools`' (`src/confine.rs`, moved there with it); `read_file` (a page of 2,000 lines and its
  `[more: ...]` line, a negative offset, the 50 KiB cap, a long line cut, `start_line` and `end_line` as aliases, a missing file's closest paths,
  no newline at the end, a binary file, a directory; the properties `prop_paging_reassembles_the_file` and `prop_same_call_same_bytes`),
  `write_file` (parents, replace, the mode kept, nothing left behind, the 1 MiB limit, the progress line), and
  `apply_patch` (two files, one a new one; a hunk that does not match changes nothing; a malformed, empty, oversized or
  NUL patch; a patch for `.git/config`, `.GIT/hooks`, `../x`, a path through a symlink, a symlink created by the patch, a
  rename into `.git` and a binary patch, each refused with the worktree and the repository's config untouched; wrong
  hunk counts applied by their lines). A patch applied or a file written is seen by the next `run_checks`, and a commit
  after a later edit is not bound to those checks. `tests/e2e.rs`'
  `the_coder_fixes_a_line_with_apply_patch_and_opens_the_pull_request` (per store): `read_file`, `apply_patch`,
  `run_checks`, `commit_and_push` and `open_pull_request` over A2A  the checks artifact bound
  to the pushed commit. The compose scenario is `SCENARIO=files sh dev/coder-e2e.sh` (the `[mock:files]` script).
* The workspace of several slots: `tests/tools.rs` (`a_second_repository_joins_the_workspace_and_repo_says_which_one`: a
  second repository is added next to the first, a missing `repo` with two slots is an error that lists them, a slot is chosen by
  name and by the repository's address, a file of one slot is not in the other, writes and patches go where `repo` says,
  progress lines name the slot, asking for a repository again keeps its slot and its work;
  `checks_and_pushes_are_per_slot_and_the_gate_binds_by_the_tree`: each push goes to its own remote, the `checks` artifact
  names its repository, the same tree checked in one slot binds a commit in the other and a different tree does not;
  `a_pull_request_needs_the_most_recent_check_of_its_code_whichever_slot_ran_it`: green in the other slot opens it, a red
  afterwards on the same code refuses it; `a_run_that_began_in_the_old_layout_keeps_working`), the unit tests of
  `src/tools/notes.rs` (the most recent check on a tree decides whatever slot ran it, the history keeps 32 and a replayed call
  replaces its own record, notes from before the history decide by `last`);
  `tests/janitor.rs` (what a sweep removes and keeps: done, failed and unknown runs, the legacy worktree; open runs, a
  directory that is not a run, the notes, the mirror and the run's branch; a cancelled sweep; the component sweeping at start and
  again and stopping when told to; a janitor that is off waiting for the stop); `tests/binary.rs`
  (`the_janitor_removes_the_workspace_of_a_finished_run_and_keeps_an_open_one`, with Postgres: the process sweeps on its
  own, a run that finishes later loses its workspace, SIGTERM stops it with exit 0; `a_sweep_of_zero_seconds_turns_the_janitor_off`;
  a bad `WORKSPACE_SWEEP_SECS` exits 78 with the other problems) and `src/config.rs`.
* GitHub credentials: the unit tests of `src/config.rs` (a token is one way; an App is the other, with the key from a
  file or from the variable, in PKCS#1 or PKCS#8, `\n` escapes accepted; both, a partial App set, an installation ID that is
  not a positive integer and a key given twice are every problem at once and never a value; a key that cannot be used is
  refused at startup naming the variable and not the key; a control plane reads none of it, bad values included;
  `an_app_without_an_installation_id_needs_its_owners` (owners in any separator and case, neither is a problem naming
  both, an entry that is no account name), `the_installation_id_and_the_owners_are_one_or_the_other` (a pin with owners,
  owners with a token), `a_star_is_any_owner` (and not beside names), and for `ALLOW_COMMANDS_NEXT_TO_SECRETS`:
  `an_app_key_file_next_to_local_commands_is_refused_unless_it_is_accepted` (the message, exit 78, `true`/`1`/`false`/`0` in any case),
  `the_deployments_where_a_command_cannot_read_the_key_start_without_the_override` (run pods, an inline key, a token, a control
  plane), `a_value_of_the_override_that_is_not_a_boolean_is_a_configuration_error` and
  `the_refusal_is_reported_with_the_other_problems_and_never_on_a_guess` (a wrong `RUN_ENVIRONMENT` is the problem, not the key)), of
  `src/redact.rs` (a secret added later is scrubbed by every clone, only the latest 128 are kept,
  `the_redactor_remembers_two_tokens_per_cached_installation`, a token is registered as it is
  handed out, an App's key is redacted as its PEM and as its body) and of `src/repos.rs` (an App mints at the API root, for the
  allowed hosts only; `an_app_without_a_pin_mints_per_owner_against_github_api_url`: two owners, an organisation and a
  person, two installations looked up with the JWT and two tokens, an owner off the list and a foreign host refused with
  nothing sent); in `tests/binary.rs`, `a_github_app_configuration_is_checked_at_startup_and_exits_78_with_every_problem`,
  `an_app_with_neither_installation_nor_owners_is_refused_at_startup` (neither, a pin with owners, owners with a token:
  78, naming the variables),
  `an_app_key_file_next_to_local_commands_is_refused_at_startup_unless_accepted` (a key file and the commands in the container: 78
  before anything starts, saying why and every setting that changes it; `false` and a word that is no boolean too; accepted, it starts
  and still warns; a key given inline starts without a warning; a control plane reads none of it. The other App tests accept the risk
  in `app_env`),
  `a_github_app_installation_gets_its_token_minted_and_opens_the_pull_request` (with Postgres: the real binary against a
  mock that hands a token for a JWT, every call to the repositories' API carries it, and no secret is in the output) and
  `a_github_app_without_an_installation_id_opens_pull_requests_for_two_owners` (two tasks for two owners: the installations
  are found with the JWT, a token is minted for each, every call to a repository's API carries its owner's token and
  never the other's, a repository whose owner is off the list is never looked up); in
  `tests/tools.rs`, `a_token_minted_while_the_process_runs_is_scrubbed_from_what_the_tools_return`; in `tests/e2e.rs`
  (per store), `a_refused_github_app_fails_the_run_naming_its_own_variables`. The compose scenarios run twice, the second time
  as an App (`GITHUB_AUTH=app`, `-f dev/compose.github-app.yaml`: an init service makes a throwaway key, and the App has
  `GITHUB_APP_OWNERS` and no pin), and assert that the mock saw the installation looked up with a JWT (the first run after the
  coder started), the trade, and that every call to `/repos/...` carried the installation token and never the JWT.
* Scratch projects: `tests/tools.rs` (`a_scratch_project_is_built_checked_and_committed_locally`: the file tools, `run_checks`
  (an artifact with no `repository`), `run_command` (a stray file and a sneaky commit are undone, as in a worktree)
  work in it, `commit_and_push` is a local commit with no artifact and no remote branch, `open_pull_request` is refused and
  points to `publish_scratch`; `a_scratch_project_needs_a_plain_name_that_no_repository_has`;
  `publish_scratch_works_only_on_a_repository_the_person_named`: refused before any mirror is made;
  `a_scratch_project_published_to_an_empty_repository_keeps_the_checks_it_passed`: the empty first commit is all `main`
  holds, the verdict bound to the pushed commit is the one the project earned (the same tree), the pull request is against
  `main`, and the project says where it went when it is changed afterwards; `publishing_twice_is_the_same_publication`;
  `a_publication_that_died_after_the_first_commit_goes_on`; `a_repository_that_has_files_needs_a_directory_or_permission_to_overwrite`
  (a hostile `path` is refused, a collision lists what is in the way and changes nothing, `overwrite` replaces what differs and
  nothing else); `an_empty_project_is_not_published_and_leaves_the_repository_empty`; which project to publish when there are
  several; `a_cancelled_run_publishes_nothing`; `the_history_of_the_project_is_not_carried_into_the_repository`),
  `tests/e2e.rs`' `a_scratch_project_is_published_to_the_repository_the_person_names` (per store: build and check, the run parks
  on the question with nothing pushed, the answer names an empty repository, publish, push, pull request),
  `tests/janitor.rs`' `a_scratch_project_with_unpushed_work_is_kept_with_its_run` (a project without a conversation, beside a
  repository, and the workspace of a run with nothing unpushed that still goes), `a_scratch_project_outlives_its_run_while_the_conversation_is_alive`, `an_idle_time_never_removes_a_scratch_project` and `an_uncommitted_change_keeps_the_workspace_of_its_run`, `tests/e2e.rs`' `a_scratch_project_is_found_again_by_the_next_task_of_the_conversation`, and the compose scenario
  `SCENARIO=scratch sh dev/coder-e2e.sh` (the `[mock:scratch]` script, which `wiremock_compose` of `adam-model-openai` plays
  against a real WireMock).
* `tests/tools.rs`: each tool against real worktrees, including the hostile
  `repo_url` shapes against the production repository policy, malformed arguments,
  `prepare_workspace` refusing a repository the person did not name (the refusal names
  `ask_user`, nothing is created) and accepting each written form of a named one.
  The unit tests of `src/tools/named.rs` pin the normalisation (every spelling, the
  sandbox address of the vendored e2e mocks, local paths, default ports, `www.github.com`,
  the configured default host) and the removal of `untrusted` fences (3 and 4 backticks, tildes,
  unclosed, the exact shape of the orchestrator's rework prompt); those of `src/agent.rs` pin what
  counts as the person's words (assistant text, other tools' results and colliding call ids do not), what
  a continued conversation adds (a repository named in an earlier task is named, the omission marker is
  skipped and nothing that only starts like it is, parts are read one by one), which `commit_and_push`
  results name a pushed branch, and the format of the stop's call id. `a_later_task_continues_the_pushed_branch_and_reports_the_same_pull_request`
  in `tests/tools.rs` is the rework at the tool level (refusals of a branch that was not pushed here, of
  another repository's, of one outside `agent/`, of one that is not on the remote; the continued worktree
  has the first task's work; one branch, two commits, one pull request reported as already open), and
  `a_second_task_continues_the_first_tasks_branch_and_pull_request` and
  `a_continued_task_refuses_what_only_the_model_or_a_fence_mentions` in `tests/e2e.rs` are it over A2A with
  `referenceTaskIds` (the model of the second task is shown the first's conversation, `continued_from` says
  which run it continued, the repository of the first task is named in the second without being repeated;
  a repository only the model or an `untrusted` fence mentions, and a branch that was not pushed here, are
  refused; `a_continued_task_finds_the_branch_in_the_history_when_the_earlier_notes_are_gone` removes the notes
  of the first run and shows the branch is still found from the two last lines of its `commit_and_push` result, and
  `a_continued_task_with_red_checks_leaves_the_branch_and_its_pull_request_alone` that the failed verdict says the
  pull request was not updated). The unit test `a_same_size_rewrite_within_the_index_tick_is_in_the_tree_id` in `src/tools/gitcli.rs`
  pins the fix of a flaky `checks_then_commit_binds_a_passing_verdict_to_the_pushed_commit`: the copy of
  the index that the tree id is computed in keeps the index's mtime, or git trusts the stat data of a file
  rewritten with the same size in the same clock tick and the tree holds its old content.
* `an_unnamed_repository_is_not_probed_for_its_default_branch` (no request, no mirror, for an unnamed
  repository with `base_branch` left out), `a_continued_branch_keeps_the_base_of_its_pull_request`,
  `a_comment_that_fails_leaves_the_update_delivered_and_the_note_is_posted_once`,
  `run_command_undoes_changes_to_the_git_configuration_and_to_refs`,
  `run_command_still_works_when_the_tree_cannot_be_computed` and
  `a_project_dependency_is_to_be_installed_and_a_nested_not_found_is_a_failed_check` are in `tests/tools.rs` too.
* `run`, `edit_file`, the scratch completion and the two check budgets (ADR 0013): `tests/tools.rs` has
  `run_keeps_what_a_command_makes_and_is_never_a_check` (a file kept, no artifact, no cycle, no check record in the notes, an earlier
  green check stale for the gate), `run_undoes_a_command_that_touches_git_entirely_and_refuses_it` (a commit, a branch, a
  ref, configuration, a rewritten `.git` file: each undone with the files it made), `run_respects_the_timeout_the_cwd_rule_and_a_missing_tool`,
  `run_works_in_a_scratch_project_and_keeps_what_git_ignores`, `edit_file_*` (once and everywhere, the closest region of a miss,
  two places refused, the path rules), `share_file_notes_what_was_shared_once` and
  `scratch_work_gets_five_check_cycles_and_a_repository_three`; `crates/adam-code-tools/src/files.rs` the closest-region cases (indentation, a
  changed word, CRLF, a long region, nothing alike); `src/agent.rs` `only_shared_scratch_work_with_no_repository_delivers_without_a_pull_request`
  and `each_kind_of_work_has_its_own_budget_in_the_verdict`; `tests/e2e.rs` (per store)
  `a_scratch_run_that_made_and_shared_a_file_completes_without_a_pull_request` (`run` makes a file, `share_file` hands it
  over, the task is `Completed` with the file as an A2A artifact, no pull request and no check),
  `a_scratch_file_that_was_not_shared_does_not_complete_the_run` and
  `a_run_in_a_repository_that_shared_a_file_but_opened_no_pull_request_still_waits`.
* Subagents (ADR 0021): `tests/agent_files.rs` has the manifest test (`explorer` and `reviewer`, each with exactly `read_file`, `list_files`,
  `find_files`, `search_files` and `run_command`) and a run where the coder prepares a workspace and the explorer's `read_file` reads a file of it;
  `tests/tools.rs` `a_subagent_works_in_the_worktree_and_on_the_budget_of_its_root_run` (a child context reads the root's
  worktree, a stranger finds none, a failed check of the subagent is a cycle of the root).
* `run_command`, the shell and the missing toolchain are tested in `tests/tools.rs`
  (`run_command_looks_around_without_reporting_checks_or_using_cycles`: no artifact, no cycle, `cat` of a
  missing file five times with a budget of three; `run_command_undoes_a_change_and_says_where_changes_go`: a new
  file, a second edit of an already modified file, deletions and a nested repository, a commit, a new branch, a
  reset, `sed -i`, each undone with the run's uncommitted work intact to the byte, ignored output allowed, reads
  that look like writes allowed; `a_missing_toolchain_is_reported_and_costs_nothing`: from both tools and from
  inside a script, no cycle, no artifact, a really failing check still costs one;
  `both_tools_run_bash_when_there_is_bash`), in `tests/e2e.rs`
  (`a_question_is_answered_from_a_look_around_and_costs_no_check_cycles`: the owner's thread, with a repository
  whose default is `master`: a guessed base refused with the list of branches, the default taken when it is left
  out, a missing file, a missing `mvn`, `git branch -r`, and a run that parks as a question with a budget of one
  cycle) and in `src/tools/shell.rs` (`missing_tool` for dash and bash lines, `login_shell`).
  The tests use a name no image has for the missing tool (`nosuchbuild`): a CI image that carries `mvn` would
  otherwise run it.
* `tests/environment.rs`, **sandbox time** (ADR 0043), against the same fake made a pod (`FakeSession::as_pod`): a command in a pod reports
  the time it ran and the pod's shape and the checks and `run_command` add to one entry; a request the pod does not make is absent; a
  command a **timeout** stopped, and one a **cancel** stopped (a call that ends in an error), still count until they were stopped;
  a command a cancel stopped counts until it stopped; the coder's own container reports where and no
  time; a pod asked for and not used is a measured zero and an environment that could not be made reports nothing. `tests/e2e.rs`
  (`the_time_of_the_coders_commands_in_a_run_pod_is_the_tasks_sandbox_usage`,
  `the_coders_commands_in_its_own_container_are_reported_as_not_measured`): over A2A, the task read after it ended carries `sandbox`.
* `tests/environment.rs`: the three tools that run a process go through a fake `Environment`
  (`FakeEnvironment` in `tests/common/mod.rs`): the command that runs is the one its session prepared (a variable the session
  adds is seen by a check), the spec has the slot's path and hides the right names and carries no
  secret, a check that times out and a check that is cancelled each tell the session which command to kill, what `ensure`
  says shows as steps of the tool call with the secret scrubbed from a detail, an environment that cannot be made (a build
  that failed with its log, a runtime that is down) is a permanent or a transient result for the model that runs nothing, uses
  no check cycle and records nothing, and is made again at the next call, and a cancel stops the wait for `ensure`. Against the
  same fake: a **broken** environment is a permanent result for `run_command` and `run_checks` that names the problem and its log,
  says to ask the person (nothing ran, the coder never makes it again by itself) and names `use_repository_environment` with
  `off: true` as the way back from a repository's image; one that is only unavailable is transient and says nothing of a broken
  environment; a cancelled check is told to the session; the `checks` artifact's `environment` (a run pod's image; absent for this
  container); a missing tool's answer in each environment; and the **real** `Local`, composed by `environment_for` as `serve` does
  it: nothing is made on the volume and the session says it is this container.
* `tests/janitor.rs` also covers the environment: it is released before the workspace is removed (and never for an open run),
  a release that fails keeps the workspace for the next sweep, and what an environment holds for runs that are over or unknown
  is released without a workspace (`orphans`), once, leaving an open run's and a name that is no run.
* `tests/tool_specs.rs`: each tool's `ToolSpec` equals `tests/fixtures/tool-specs/<tool>.json`, the JSON of
  the hand-written tools, so a change to what the model is told is a reviewed diff. The one expected difference
  is normalised: an optional argument is `"type": ["string", "null"]` in a derived schema. Regenerate with
  `ADAM_UPDATE_SNAPSHOTS=1 cargo test -p adam-coder --test tool_specs`. The same file checks that the
  agent refuses to build without the `ToolEnv` as state.
* `adam-workspace/tests/workspace.rs`: the host allowlist, local paths, scoped
  tokens, and a wiremock "evil" git host that must never be contacted.
* `tests/binary.rs` also covers placement: a pinning placement without `WORKER_ID`, `a2a-only` and
  an unknown placement each exit 78 naming the variable and connecting to nothing, and an
  `affinity` worker creates `WORKSPACE_ROOT/<WORKER_ID>` (with Postgres).
* unit tests: configuration (including `ROLE`: the default, each value, an unknown one, the
  variables each role requires, and that `Config::worker` is `Some` exactly for the roles that
  run workers; and placement: the default, each variant, `WORKER_ID` required by the pinning
  ones and validated as a safe name, `a2a-only` and unknown values refused, a control plane
  ignoring both), the folder each placement gives the workspaces (`src/repos.rs`), prompt,
  shell execution (timeout
  kills the process group and tells the session, output tail, cwd confinement, hidden secrets, a spec the environment
  refuses, a program that cannot start), run
  notes, the exit code of each root cause (`src/exit.rs`), and the scrubbing
  and bounding of failure text (`src/agent.rs`, `src/redact.rs`).

The fake agent binary is built by the tests themselves (`CARGO_BIN_EXE_*`
exists only inside `adam-acp`): `tests/common/mod.rs` runs
`cargo build -p adam-acp --bin adam-acp-fake-agent` with the same profile and
target directory as the running test executable (derived from
`current_exe()`), through `$CARGO`.

* **Run pods, in `src/config.rs` and `tests/environment.rs`.** The configuration: `RUN_ENVIRONMENT` is `local` unless it says `kubernetes` (and the
  run pod variables of a local deployment are not read), the defaults and every variable, the removed variables (each ignored and named, and `DEVCONTAINER_RUNTIME=podman` refused naming ADR 0052)
  refused with exit 78, and each wrong run pod variable a problem naming it. The wait for a slot (`ToolEnv::with_unavailable_wait`): an environment that
  is unavailable for one call is waited for and then works, with the step `env:<run>:slot` running and then completed; a wait that runs out is the tool's
  transient result, bounded by the wait, with nothing run in this container; a cancel ends the wait; only `Unavailable` is waited for, and where the
  setting is absent the first `Unavailable` is the result at once. The pods themselves are tested in
  [`adam-env-kubernetes`](../../crates/adam-env-kubernetes/README.md#tests).

## Live smoke test (manual, not run in CI)

Proves the real chain: gateway and GitHub. Needs a sandbox repository
you can push branches to and open pull requests in (for example
`you/adam-coder-sandbox`, with a `README.md` and a trivial check such as a
`justfile` with `test:` or a `cargo test`), a GitHub token with `contents` and
`pull requests` write on it, an OpenAI-compatible gateway with a model that can
call tools.

```sh
docker compose up -d --wait postgres     # from the repository root
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/adam_test
export MODEL_BASE_URL=https://your-gateway.example/v1
export MODEL_API_KEY=...
export MODEL=your-model-alias
export GITHUB_TOKEN=github_pat_...
export A2A_BEARER_TOKENS=dev-token
export PUBLIC_URL=http://127.0.0.1:8080/
export WORKSPACE_ROOT=$(mktemp -d)
cargo run -p adam-coder                  # JSON logs on stdout
```

In another terminal (the wire shape is A2A 1.0 JSON-RPC over SSE):

```sh
curl -N http://127.0.0.1:8080/ \
  -H 'Authorization: Bearer dev-token' -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":"1","method":"SendStreamingMessage","params":{"message":{
        "messageId":"m1","role":"ROLE_USER","parts":[{"text":
        "In https://github.com/you/adam-coder-sandbox (base branch main), add a file hello.txt containing hello. Run the repository checks before opening a pull request."}]}}}'
```

Expected: a stream of status updates whose messages include the file tools' steps (`Write a file`, then
`Write ...: done`) and `running checks: ...`, then artifacts `checks` (twice: of `HEAD`, then bound to the pushed commit), `branch` and `pull_request`,
then `TASK_STATE_COMPLETED`. Send only "Hi" instead and the task ends `TASK_STATE_INPUT_REQUIRED` with
the model's question, which should be a greeting that says the agent's name (`Adam`) and what it does in one
sentence and asks what it can help with ([Who it is](#who-it-is)); "What is your name?" and "List me all
your tools" (each a new task, or an answer to the open one) should be answered in plain words, with no tool signatures.
That is what the instructions ask for; that a live model follows them is *unverified* until this has been run. Verify:

* the pull request URL from the artifact opens on GitHub, from a branch
  `agent/<run id prefix>` with one commit, and its body has a summary and a
  verification section;
* `git ls-remote` on the sandbox shows the branch;
* the logs never contain the tokens;
* kill the process mid-run (`kill -9`), start it again: the run continues, and
  no second pull request appears;
* re-run with a task whose check cannot pass (`... and make `false` pass`) and
  `MAX_CHECK_CYCLES=2`: the task ends `TASK_STATE_FAILED` with the findings and
  opens nothing.

For a run without a real gateway or GitHub, `compose.yaml` provides a mock
model, a mock GitHub API and a local git remote; see [Run it locally](../../docs/how-to/run-locally.md)
and [the local stack](../../docs/reference/dev-stack.md). The models are scripted: a task ends in a branch on the git
remote and one pull request on the mock GitHub, and `dev/coder-e2e.sh` (run by
`.github/workflows/coder.yml` on the image it builds) checks exactly that.

Record the pull request URL and the log excerpts in the pull request that lands
this change. (Not run by the author of this crate: no gateway or GitHub access
in the environment it was written in.)

Session limits ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md) slice 4): `SESSION_MAX_OPEN`, `SESSION_MAX_WORKING`, `SESSION_MAX_ROUNDS` and `SESSION_IDLE_DAYS` (see `docs/reference/environment.md`) reach the coder's background helpers: `src/serve.rs` gives them to the definition before the agent is built, and the root's file may only lower them. Nothing under `src/tools` changed. There is no test that the coder's limits reach its agent: `build_agent` needs a model, GitHub and workspace configuration, so the wiring (one `session_limits` call) is covered by the assembly and `adam-agent` tests of the same call.

## Configuration file

Besides the environment, `adam-coder` reads an optional YAML or JSON file ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)): `--config <path>`, else
`ADAM_CONFIG`, else `/etc/adam/adam.yaml` when it exists. Every variable is also a key (`adam_coder::config::keys()`, the
rows of `adam_service::KEYS` and its own); the environment wins, a blank variable is unset, a secret is written
`${VAR}` or `${file:/path}`, and an unknown key or a bad value is exit 78 on standard error before the logger starts
(`log.filter` and `otel.*` are read from the file too). The startup log names the file and the keys it gave, never
their values. With no file nothing changes. `adam_coder::Config::from_settings` reads through the loader;
`from_env` and `from_lookup` are as before. `tests/config_table.rs` keeps the table whole: every variable the parser
asks for is a row and each row is asked for, the reference page lists the same names, each key alone in a file equals its
variable alone, a table default equals the parser's own, and a deprecated alias has no key. The deprecated aliases
and the removed variables (`adam_coder::config::ENV_ONLY`) have no key and are read from the environment only.

### The `config` command and the schema (ADR 0099, slice C3)

`adam-coder config print [--sources]` prints the configuration in force as YAML (each key some layer set, every secret as
`"<redacted>"`; `--sources` ends each line with `# default`, `# file` or `# env`). `adam-coder config print --emit-file [PATH]`
writes a file for the current environment, secrets as `${VAR}` references and never values, to adopt an environment-only
deployment. `adam-coder config check` loads the file and the environment, runs this binary's own parser and lists every
problem; exit 0 when it is valid, 78 when it is not, 64 for a wrong command line. `--config <path>` works before and after
`config`. None of them starts a logger, a listener or a connection.

The JSON Schema of the file is `docs/reference/adam-coder.config.schema.json` (`adam_coder::config::SCHEMA_URL` is its `$id`), generated
from `adam_coder::config::keys()`; `ADAM_UPDATE_GOLDEN=1 cargo test -p adam-coder --test config_schema` rewrites it. The examples are
`docs/reference/config-examples/adam-coder.*`. `tests/config_schema.rs` proves the committed schema equals the generated one,
that it agrees with the loader on every key, that every example validates, and the redaction and `--emit-file` rules;
`tests/config_command.rs` runs the process: exit codes, every problem at once, `--config` on both sides, and a planted
secret that no output holds.
