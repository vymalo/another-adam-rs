# Processes

With `PERSON_MODE` on, a slot's mirror is the person's, `git/p-<label>/<host>/<owner>/<repo>.git`
([`adam-workspace`](../../adam-workspace/docs/a-mirror-for-each-person.md#a-mirror-for-each-person)). The mounts follow the path of the slot's own mirror.
A pod therefore mounts that mirror and the worktree directories of its own slots, and nothing under another person's
`git/p-<label>/`. No mount comes from a repository's address.
Test: `a_pod_mounts_the_mirror_of_its_own_person_and_nothing_of_another`. The chart mounts the volume whole and the coder
narrows that mount with these `subPath`s, so the chart needs no change for a person. On a cluster, the test
`person_mirrors_against_a_real_cluster` (`tests/cluster.rs`, run by `deploy/coder/tests/kind-person-mirrors.sh`) makes the pods of two
people on one repository and lists what each sees.

## Processes
