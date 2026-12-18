# Check a release

Part of [deploy and check a release](../releases.md).

```sh
cosign verify ghcr.io/vymalo/another-adam-rs/coder:X.Y.Z \
  --certificate-identity "https://github.com/vymalo/another-adam-rs/.github/workflows/release.yml@refs/tags/vX.Y.Z" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

Use the same command with `.../agent:X.Y.Z` (the slim agent image) and `.../charts/coder:X.Y.Z` (the chart). The
provenance and SBOM are in the image index: `docker buildx imagetools inspect` with `--format '{{json .Provenance}}'`
or `'{{json .SBOM}}'`.

## Check an `adam-agent` archive

Verify the signed checksums, then the archive:

```sh
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
  --certificate-identity "https://github.com/vymalo/another-adam-rs/.github/workflows/release.yml@refs/tags/vX.Y.Z" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
sha256sum --check --ignore-missing SHA256SUMS
```
