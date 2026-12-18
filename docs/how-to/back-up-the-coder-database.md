# Back up the coder's database

The coder keeps every run and its journal in one PostgreSQL database. Lose it and you lose the run ledger, not pushed
branches or pull requests. The chart can back the database up to S3; it is off by default. This covers the database the
chart makes (`database.enabled: true`): back up your own where you made it. The chart refuses `database.backup.enabled`
with `database.enabled: false`.

| You need | Why |
|---|---|
| CloudNativePG with the barman-cloud plugin, and cert-manager | the plugin archives the WAL and takes base backups. Check: `kubectl get crd objectstores.barmancloud.cnpg.io` |
| an S3 bucket and region (`us-east-1` for a server with no regions) | where backups go |
| a Secret in the release namespace with an access key id and secret | the plugin reads it; the chart never holds it. Give the key only put, get, list and delete on the prefix |

* [Turn it on](back-up-the-coder-database/turn-it-on.md)
* [Restore and check it works](back-up-the-coder-database/restore-and-check.md)

Also: [deploy the coder](deploy-the-coder.md). `database.backup` in the chart's `values.yaml` lists every value.
