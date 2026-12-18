# Implementations

The disk reserve is the one field `lower` tightens the other way: the stricter reserve wins, since
a lower budget must not keep less free. A fixed reserve and a ratio cannot be compared without the
disk, so the ratio is kept (it follows the disk).

## Implementations

* [`adam-admission-local`](../../adam-admission-local/README.md): `LocalAdmission`, tokio semaphores
  in one process.
* `StoreAdmission` (counted in the run store, several replicas) is decided later, in the component
  that needs it.

Every implementation passes [`admission_conformance!`](../../adam-admission-testkit/README.md).

## Tests
