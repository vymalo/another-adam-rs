# Store testkit: claims and leases

- `lease_until_reports_the_lease`: nothing before a claim or for an unknown run. Then the end of the claim or renewal,
  unchanged after a commit or a stranger's release, nothing after the holder's release, and an expired lease as it was.
- `worker_leases_*`: the sweep frees every run lease of the worker (runs claimable at once, owner kept), leaves another
  worker's lease alone, and leaves a lease the owner does not hold. It keys on the holder.
- Pinned claims (`ClaimScope::Pinned`): an owned run goes to no other worker while released or after a commit, but is
  adopted (the claimant becomes owner) once the owner's lease expired. The first pinned claim sets the owner. An `Any`
  claim neither reads nor sets it.
- Races: 4 workers on 48 runs split them exactly once, each getting its own. 8 workers on 40 push configs split them
  exactly once.
