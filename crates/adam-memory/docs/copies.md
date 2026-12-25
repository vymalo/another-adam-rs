# adam-memory: several copies of one L1

A person can have several devices, each with a folder of its own. The copies of one scope end up the same when each hears the other's changes. This page says how, and what a carrier between two machines must do. Nothing in this repository carries changes over a network yet: `pull(from, to, scope, since)` joins two copies in one process.

## The rules

- **One writer.** Each copy has an `Origin`, an id made by chance on its first open. It writes its own attempts and nobody else's, so no two copies edit one entry. A recall serves the attempts of all of them together.
- **A forget reaches every copy.** It leaves a tombstone: a digest of the root cause and an `epoch`, the number of times it was forgotten. What was written before is dropped at once, also where it arrives after the tombstone. An attempt recorded later has the new epoch, and opens a new problem everywhere.
- **No clock decides.** An entry has a `version` that only its own copy raises. A device with a wrong clock loses nothing.
- **Twice is once.** A change may come again, in any order and through any copy.
- **A sweep is local.** It is housekeeping, not a change to tell. Each copy sweeps itself.

```mermaid
sequenceDiagram
    participant L as Laptop's copy
    participant C as Carrier
    participant S as Server's copy
    Note over C: knows the scope from the session it verified
    C->>L: changes(scope, since)
    L-->>C: its attempts, tombstones, next cursor
    C->>S: apply(scope, change), for each
    alt new here
        S-->>C: true
    else known, forgotten since, or names this copy as its origin
        S-->>C: false
    else a secret, an address, over a bound
        S--xC: refused, nothing stored
    end
    C->>C: keep the cursor once all are applied
```

One root cause, in every copy:

```mermaid
stateDiagram-v2
    [*] --> Held: record, or apply a problem
    Held --> Held: record, observe, apply a higher version
    Held --> Forgotten: forget, or apply a tombstone
    Held --> [*]: sweep
    [*] --> Forgotten: forget what is not held here
    Forgotten --> Held: record again (new epoch)
    Forgotten --> Forgotten: apply a problem of an older epoch (dropped)
```

The code: `Shelf::record`, `forget`, `changes`, `apply` and `bury` in `src/shelf.rs`, `pull` in `src/copies.rs`.

## What a carrier must do

- **Name the scope itself**, from the session it verified. A change carries none, and a scope the other side sends is not to be believed: it would let one person write into another's memory.
- Keep the cursor `changes` answered only after every change was applied. A lost cursor costs a full read, nothing else.
- Go on after a refusal of class `Invalid` or `Rejected`, and stop at any other failure, as `pull` does.
- Bound what it accepts. A tombstone takes no place under a bound, so a copy never refuses to forget.

## The folder

| File | Holds |
|---|---|
| `<root>/.origin` | this copy's id. **Do not copy it to another agent's folder**: two copies with one id replace each other's attempts elsewhere |
| `<scope>/<problem>.json` | this copy's attempts |
| `<scope>/<problem>.<copy>.json` | another copy's attempts |
| `<scope>/<digest>.gone` | a tombstone, with no text. The digest hides the text from a reader, not from someone who guesses it |

A folder from before the copies needs no change: its files count as this copy's first writes. A damaged problem file stops only what needs it. A damaged tombstone stops the whole scope, because what it forgot could come back.
