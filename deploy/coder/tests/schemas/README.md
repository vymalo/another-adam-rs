# CRD schemas for kubeconform

The chart renders four custom resources: a CloudNativePG `Cluster`, a `ScheduledBackup` and a barman-cloud `ObjectStore` (the last two only with `database.backup.enabled`), and an `ExternalSecret`. The
`coder` workflow validates them with kubeconform against the JSON schemas in this directory.

These files are byte-for-byte copies from
[datreeio/CRDs-catalog](https://github.com/datreeio/CRDs-catalog) at commit
`ad3b08c5045129d7bb1eeffd8e61719b2c8dd1e2` (the Cluster and ExternalSecret fetched 2026-09-29, the other two 2026-12-14):

| File | Resource |
|---|---|
| `postgresql.cnpg.io/cluster_v1.json` | `postgresql.cnpg.io/v1` `Cluster` |
| `postgresql.cnpg.io/scheduledbackup_v1.json` | `postgresql.cnpg.io/v1` `ScheduledBackup` |
| `barmancloud.cnpg.io/objectstore_v1.json` | `barmancloud.cnpg.io/v1` `ObjectStore` |
| `external-secrets.io/externalsecret_v1.json` | `external-secrets.io/v1` `ExternalSecret` |

They are vendored because CI used to read the catalog live from `raw.githubusercontent.com`. When
that returned HTTP 500 on 2026-09-29, the image job was skipped and no image was published for that
commit. The core Kubernetes schemas are still downloaded, and the workflow retries that download.

To update, pick a newer catalog commit and fetch the same paths. If the chart gains a custom
resource, add its schema here, because kubeconform fails on a kind that has no schema.

```sh
C=<catalog commit>
for f in postgresql.cnpg.io/cluster_v1.json postgresql.cnpg.io/scheduledbackup_v1.json \
    barmancloud.cnpg.io/objectstore_v1.json external-secrets.io/externalsecret_v1.json; do
  mkdir -p "deploy/coder/tests/schemas/$(dirname "$f")"
  curl -fsSL -o "deploy/coder/tests/schemas/$f" "https://raw.githubusercontent.com/datreeio/CRDs-catalog/$C/$f"
done
```
