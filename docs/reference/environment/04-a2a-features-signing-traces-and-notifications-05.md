# Optional a2a features, signing, traces and notifications (5)

### The process's own leaf and the signature of a model call

Every profile can hold a signing leaf of its own (ADR 0109): a key made in memory at start, never written to disk or to
the environment, and a short certificate for it. The process is not dumpable (`PR_SET_DUMPABLE` 0, first thing in
`main`, logged), so a command run by the process cannot read the key. `LEAF_SOURCE` says where the leaf comes from. The
settings are shared by both profiles and read by every role.

| Variable | What it does | Default |
|---|---|---|
| `LEAF_SOURCE` | `issuer`: a CSR and the pod's projected service-account token go to the deployment's issuer (`leaf/v1`), and a new key and leaf are asked for at two thirds of each leaf's life. `files`: a PEM chain and its PKCS#8 key from files, for tests and for operators with their own tooling. `none`: no leaf, nothing is signed, readiness depends on no leaf. Any other word is exit 78 | `none` |
| `LEAF_ISSUER_URL` | with `issuer`: the issuer's in-cluster address, an absolute `http` or `https` URL. Without it, exit 78. Set with another source, exit 78 | unset (required with `issuer`) |
| `LEAF_ISSUER_AUDIENCE` | with `issuer`: the issuer's name, the audience of the projected token | `another-idp` |
| `LEAF_TOKEN_PATH` | with `issuer`: where the kubelet projects the token; read at every request, because it rotates | `/var/run/secrets/another/issuer/token` |
