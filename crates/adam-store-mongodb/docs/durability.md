# MongoDB store: durability

An acknowledged write must survive a crash. A standalone `mongod` on its defaults (`w: 1`, no `j`) acknowledges
before the journal flush: `acknowledged_writes_survive_a_server_kill` lost a commit in 5 of 8 runs on MongoDB 8.0.

So the store takes the `Database` handle's write concern (a URI's `w=`, `wtimeoutMS=`, `journal=`) **and adds
`j: true`**.

| Deployment | An acknowledged write survives |
|---|---|
| standalone, any URI | a crash or `SIGKILL` of the server |
| replica set, `w=majority` (or the server default) | the above, and the loss of a minority of members |
| replica set, `w=1` | a primary crash only if it recovers. Use `w=majority` for failover |

The adapter never weakens the URI. `w` and `wtimeoutMS` stay as given. `j` is only raised: `journal=false` is
overridden. A handle passed to `MongoStore::new` is read the same way.

Cost: a flush per write. The conformance, property, race and fault suites ran 15 to 50 percent longer (noisy).
