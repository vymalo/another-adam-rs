# Tests (7)

  is no bare fallback. So **`isolation() == Full` implies the app's own git is held too**: a host needs no other check
  to offer a mode that never asks. With no governor, or a governor whose backend is not a sandbox (rlimits, a systemd
  scope), git runs as it did, and in the deployment's git sandbox when `GIT_SANDBOX_SOCKET` is set. The folder's `.git`
  is read-only in there, so a git that must write (a commit) is not one of the file tools' questions.
* **With a sandbox attached, the listing tools never show more than without one.** When git does not answer in the
  sandbox (the sandbox refused it, git did not start, any failure), `list_files`, `find_files` and `search_files` give an
  error: they do not walk the folder, which would show the files the repository's ignore rules hide (a `.env`). The
  only failure that lets the walk go on is git's own "not a git repository", the answer it gives without a sandbox too.
  `git` must be reachable at the sandbox's system `PATH` (`/usr/bin/git`).
* **A folder inside a larger repository** (the common case: the project is a subfolder) keeps the ignore rules of the
  folders above it, and the repository's history stays out of the sandbox. For the host's own git only, the
