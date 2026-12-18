# Grading: the container and the verdict

Part of the [bench guide](../README.md). Code: `bench/lib/grade.mjs`.

**Grading.** The stripped patch is applied in a **new container of the task image, by digest**. `/tests` is mounted **read-only in that container only**. Then `bash /tests/test.sh` runs, and the reward is read from a directory made empty for that attempt, after the container ended. Tests and patch are mounted from the harness's own directories. The logs directory is new for each attempt. The reward is opened without following a link and without blocking.

A pass needs **all** of: exit status 0, a reward of exactly `1` written during the attempt, and no error.

* A reward of `1` with another exit status is a fail and **suspect**.
* A patch whose added lines mention `reward.txt`, `/logs/verifier`, `/tests/` or `test.sh` is graded as it is and **suspect** too.
* The agent's container is on the slot's internal network (the meter, the git server, postgres, the mock). The grading container has the verifier's network.

**Three attempts; two of three pass; a split is `flaky`.** An attempt that ends in an infrastructure error (exit 125, 126, 127, 98, or a container timeout) is tried again, at most twice. If it is still one, the grade is **`invalid`**: left out of the rates and listed in the report, never a fail. A patch that does not apply is a fail.

**Suspect list.** The report lists every suspect run: the reasons, what was stripped, the patch's path. A suspect run is graded and counted as it is.
