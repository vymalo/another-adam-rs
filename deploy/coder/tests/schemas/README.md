# CRD schemas for kubeconform

The `coder` workflow validates the chart's four custom resources with kubeconform against these JSON schemas. They are byte-for-byte copies from [datreeio/CRDs-catalog](https://github.com/datreeio/CRDs-catalog) at commit `ad3b08c5045129d7bb1eeffd8e61719b2c8dd1e2` (fetched 2026-09-29 and 2026-12-14).

| File | Resource |
|---|---|
| `postgresql.cnpg.io/cluster_v1.json` | `Cluster` |
| `postgresql.cnpg.io/scheduledbackup_v1.json` | `ScheduledBackup` (with `database.backup.enabled`) |
| `barmancloud.cnpg.io/objectstore_v1.json` | `ObjectStore` (with `database.backup.enabled`) |
| `external-secrets.io/externalsecret_v1.json` | `ExternalSecret` |

They are vendored because a live read of the catalog returned HTTP 500 on 2026-09-29. The image job was skipped and no image was published for that commit. The core Kubernetes schemas are still downloaded, with retries.

To update, pick a newer catalog commit and fetch the same paths. A new custom resource in the chart needs its schema here: kubeconform fails on a kind with none.

```sh
C=<catalog commit>
for f in postgresql.cnpg.io/cluster_v1.json postgresql.cnpg.io/scheduledbackup_v1.json \
    barmancloud.cnpg.io/objectstore_v1.json external-secrets.io/externalsecret_v1.json; do
  mkdir -p "deploy/coder/tests/schemas/$(dirname "$f")"
  curl -fsSL -o "deploy/coder/tests/schemas/$f" "https://raw.githubusercontent.com/datreeio/CRDs-catalog/$C/$f"
done
```
