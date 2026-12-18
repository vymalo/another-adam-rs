# The bench: task images just in time

Part of [the runner, the pilot and the run](the-runner-pilot-and-run.md). `lib/images.mjs`, `lib/stack.mjs`.

* Two slots never pull the same image twice (one in-flight promise each).
* A grading that needs the internet is **alone** in its window: gradings take the shared side of one lock, a window the exclusive side. No grading of an agent's patch ever has a route out, and two windows never overlap.
* An own task's image is built where `bench tasks build` ran, in the host's store. A start checks that every own image is there **before anything is spent**; a regrade makes the image present first.

## Public task images

A public task's image is on disk only while its runs happen.

* Before a task's first run in a pass the harness pulls it **by digest** (the lock's) if it is not in the store. It pulls once, however many slots ask. A present image is the pinned one.
* When the last run of an image in the pass ends, `releaseImage` runs `docker image rm`, no force. Two tasks that share an image hold it until the last run of either.
* It is never removed while a run uses it, and never for the coder, the workspace image or an own task. A failed removal is printed (`image not removed`) and changes nothing.
* A failed pull is `Failed_infra` with the reason `image_pull` for that run: tried again, never a fail.
* The pilot releases its images when it ends; `run` and `regrade` pull again.
* **`--keep-images`** (on `pilot`, `run`, `regrade`, `doctor` and `tasks check`) keeps every image.
