# Back up the database: restore and check it works

Part of [back up the coder's database](../back-up-the-coder-database.md).

A restore makes a new Cluster that reads from the store. It is not part of this chart: use CloudNativePG's recovery
from an `ObjectStore` (*unverified*: nobody has tried a restore from this chart). After restoring under the old name,
set a new `database.backup.serverName`: CloudNativePG refuses to archive into a path that holds another server's files.

```sh
kubectl -n coder get scheduledbackup,backup
kubectl -n coder get cluster <release>-db -o jsonpath='{.status.conditions}'
```

A `Backup` reaches `completed` and the Cluster reports `ContinuousArchiving` true. Test a restore into a scratch
namespace before you rely on it.
