# Turn-signature test vectors (test only)

**Every key and certificate in this folder is test material only.** Each file is named `*.test-only.*`, each PEM starts
with a `TEST ONLY` line, and the JSON says `"test_only": true`. They are made from fixed labels so that anyone can
make them again; none is used anywhere but in tests.

They are adam's own vectors for the request signature, the value of `Turn-Signature`
([ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md), *Amended 2026-12-01*): a detached,
untagged `COSE_Sign1` over deterministic CBOR.

## The files

| File | What it holds |
|---|---|
| `turn-signatures.test-only.json` | `chains`: each key's certificates, leaf first, as base64 DER. `cases`: four honest signatures with their inputs and every intermediate value in hex (protected header, `external_aad`, `Sig_structure`, signature). `refused`: sixteen messages signed validly by the device key with something wrong in their form, and the answer a verifier gives |
| `keys/*.test-only.key.pem` | The PKCS#8 private keys: `device-ed25519`, `run-ed25519` and `p256` |
| `chain/*.test-only.crt.pem` | The leaf of each key, and `root`, the test root that issues `run-ed25519` and `p256`. `device-ed25519` signs itself |
| `generate.py` | Writes all of it. `python3 generate.py --check` writes into a scratch folder and fails on any difference. Needs only the Python `cryptography` package |

## The cases

| Case | Key | What it shows |
|---|---|---|
| `device` | `device-ed25519`, a self-signed Ed25519 leaf | A device-style key, no query |
| `cloud` | `run-ed25519`, an Ed25519 leaf under the test root | A cloud-style key, with a query |
| `p256` | `p256`, a P-256 leaf under the test root | `alg` `-9` in `external_aad`; adam does not sign with P-256, so the test checks the bytes signed |
| `no-prompt` | `device-ed25519` | adam's own: a run with no prompt signature writes `null` as the prompt's nonce |

Every signature is deterministic: Ed25519 by RFC 8032, and ECDSA by RFC 6979. The generator checks each honest
signature with the key's public half as it writes it.

## Who reads them

`crates/adam-core/tests/request_signature.rs`:

- reproduces the `device`, `cloud` and `no-prompt` strings byte for byte with `sign_request_at`;
- checks `request_external_aad` and `request_signed_bytes` against every case, the P-256 one included;
- verifies each string with `verify_request`, and refuses it for a changed body, path, query, method, run or prompt nonce;
- refuses every `refused` message with the answer the file gives.

Change the format, then run `python3 generate.py` and commit what it writes. Never edit the JSON by hand.
