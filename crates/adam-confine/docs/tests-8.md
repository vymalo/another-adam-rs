# Tests (8)

  `.gitignore` files from the repository's top down to the folder, and the person's global excludes file, are bound
  read-only at their own paths, and git is given a synthetic empty repository (`GIT_DIR`, with `GIT_WORK_TREE` the
  top) that carries a copy of the repository's `info/exclude`. Git then applies the same rules and sees no history, no
  index, no configuration of the repository. The listing is the untracked files no rule hides: a file that is tracked
  **and** matches an ignore rule is shown by a git with the real index and not by this one (less, never more), and
  `status` says everything is untracked. The sandbox stays `Full`: nothing of the real `.git` is mounted.
* A command that starts in a process that is already nicer than 10 (a build at idle priority) still starts: the
  command's niceness is the larger of the two, never a value the process may not set.
* Of the temporary root, only directories the sandbox made (they hold a marker) are ever removed, never one found by its
  name alone.
* `tests/sandbox.rs` runs every escape without the sandbox first (it must work) and then in it. CI sets
  `ADAM_TEST_REQUIRE_SANDBOX=1` where the job's first step finds the runner can make `Full` (job `sandbox`, part of the
