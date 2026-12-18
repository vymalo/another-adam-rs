# Guarantees (3)

  transaction-mode pooler (PgBouncer default) silently breaks it.
* Signals only trigger a re-read; the version compare-and-swap decides every
  race, so a spurious or late signal costs one poll.
