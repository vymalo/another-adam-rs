# Back up the coder's database

The coder keeps every run, and its journal, in one PostgreSQL database. If you lose it, you lose the run ledger: the running and finished runs. You do not lose pushed branches or pull requests. The chart can back the database up to an S3 bucket. The backup is off by default. This page turns it on.

It covers the database the chart makes itself (`database.enabled: true`). For your own database, back it up where you made it. The chart refuses `database.backup.enabled` with `database.enabled: false`.

## What you need

| You need | Why |
|---|---|
| the CloudNativePG operator with the barman-cloud plugin, and cert-manager | the plugin archives the write-ahead log (WAL) and takes the base backups. Check with `kubectl get crd objectstores.barmancloud.cnpg.io` |
| an S3 bucket and its region | where the backups go. Use `us-east-1` for a server that has no regions |
| a Secret in the release namespace with an access key id and a secret access key | the plugin reads them. The chart never holds them, and a value in `values.yaml` is not read |

Give the key only the rights it needs on the bucket's prefix: put, get, list and delete.

## Turn it on

Make the Secret first. Any way works, an `ExternalSecret` included:

```sh
kubectl -n coder create secret generic coder-s3 \
  --from-literal=ACCESS_KEY_ID=... --from-literal=ACCESS_SECRET_KEY=...
```

Then set the values:

```yaml
database:
  backup:
    enabled: true
    s3:
      bucket: my-coder-backups
      region: eu-central-1
      prefix: coder          # optional folder in the bucket
      # endpoint: https://s3.example.com   # a server that is not AWS S3
    credentialsSecret:
      name: coder-s3         # keys default to ACCESS_KEY_ID and ACCESS_SECRET_KEY
    retention: 30d           # a recovery window: Nd, Nw or Nm
    schedule:
      cron: "0 17 3 * * *"   # six fields, seconds first: 03:17:00 UTC every day
```

`helm template` refuses the render when:

- the bucket, the region or the Secret name is missing;
- the cron has five fields;
- `retention` is not a number followed by `d`, `w` or `m`.

## What the chart renders

Only with `database.backup.enabled: true`:

- an `ObjectStore` (`<release>-db-backup`) with the destination, the retention and the credentials reference;
- a `ScheduledBackup` of the same name, on the plugin's method, with your schedule. `schedule.immediate: true` (the default) takes one backup as soon as the plugin is in place;
- a `plugins` entry on the `Cluster`, which makes the plugin the WAL archiver.

The plugin adds a server name below the prefix. It is the Cluster's own name unless you set `database.backup.serverName`.

## Restore

A restore makes a new Cluster that reads from the store. It is not part of this chart. CloudNativePG's recovery from an `ObjectStore` does it (*unverified* here: nobody has tried a restore from this chart). After you restore under the old name, set a new `database.backup.serverName`. CloudNativePG refuses to archive into a path that holds another server's files.

## Check it works

```sh
kubectl -n coder get scheduledbackup,backup
kubectl -n coder get cluster <release>-db -o jsonpath='{.status.conditions}'
```

A `Backup` reaches `completed`, and the Cluster reports `ContinuousArchiving` as true. Test a restore into a scratch namespace before you rely on it.

## Next

- [Deploy the coder](deploy-the-coder.md): the install, the secrets and the upgrade.
- `database.backup` in the chart's `values.yaml` lists every value, with its rules.
