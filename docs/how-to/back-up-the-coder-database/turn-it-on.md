# Back up the database: turn it on

Part of [back up the coder's database](../back-up-the-coder-database.md). Make the Secret first (an `ExternalSecret` works too):

```sh
kubectl -n coder create secret generic coder-s3 \
  --from-literal=ACCESS_KEY_ID=... --from-literal=ACCESS_SECRET_KEY=...
```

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
    retention: 30d           # Nd, Nw or Nm
    schedule:
      cron: "0 17 3 * * *"   # six fields, seconds first: 03:17:00 UTC daily
```

`helm template` refuses a missing bucket, region or Secret name, a five-field cron, and a `retention` that is not a
number plus `d`, `w` or `m`.

It renders three objects. An `ObjectStore` (`<release>-db-backup`). A `ScheduledBackup` of the same name (`schedule.immediate: true`, the default, takes one at once). A `plugins` entry on the `Cluster` that makes the plugin the WAL archiver. The plugin adds a server name below the prefix: the Cluster's name, unless you set `database.backup.serverName`.