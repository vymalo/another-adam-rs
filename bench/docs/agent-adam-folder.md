# The bench: adam's agent folder

Part of [the agents](the-agents.md), after [the settings](agent-adam-settings.md).

`ensureAgentFolder` (`lib/gitops.mjs`) makes it once for the pinned revision and step limit. It runs `git archive` at the pin, removes `mcp.json`, sets `max_turns`, all in a temporary directory beside the destination, then renames it into place. A rejected preparation cleans up. A process killed mid-way leaves the temporary sibling, never a partial destination, and a later preparation ignores it.

Two slots asking for the same folder make it once. They are serialised per destination, so the second finds the first's marker. It never deletes a folder the first coder may have mounted. A second harness process on the same home is refused by the ledger's lock.
