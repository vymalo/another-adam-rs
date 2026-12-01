#!/usr/bin/env python3
"""TEST ONLY. Writes adam's turn-signature vectors in this folder, or checks them.

    python3 generate.py           write every file
    python3 generate.py --check   write into a scratch folder, compare byte for byte, exit 1 on a difference

Needs only the Python `cryptography` package (41 or later: deterministic ECDSA).

Every key here is made from a fixed label, every certificate from fixed names, serials and dates, and every signature is
deterministic (Ed25519 by RFC 8032; ECDSA P-256 by RFC 6979), so two runs write the same bytes. None of it is used
anywhere but in tests.

The format (adam ADR 0068, amended 2026-12-01): an untagged COSE_Sign1 (RFC 9052) over deterministic CBOR
(RFC 8949 4.2.1), detached, sent as base64url without padding:

    [ << {4: kid, 15: {6: iat, 7: nonce}} >>, {}, null, signature ]
    Sig_structure = ["Signature1", protected, external_aad, h'']
    external_aad  = [1, 3, alg, run, method, path, query or null, sha256(body), prompt_nonce or null]

kid is the first 8 bytes of the SHA-256 of the leaf's DER; alg is -19 (Ed25519) or -9 (P-256, r || s).
"""

import base64
import datetime
import difflib
import hashlib
import json
import pathlib
import sys
import tempfile

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, ed25519
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
from cryptography.x509.oid import NameOID

HERE = pathlib.Path(__file__).resolve().parent
BANNER = "TEST ONLY: adam-rs turn-signature vectors. Never use this key or certificate anywhere else.\n"


# ---- deterministic CBOR, the subset the format uses ----------------------------------------------------------------


def head(major: int, n: int) -> bytes:
    if n < 24:
        return bytes([major << 5 | n])
    for info, size in ((24, 1), (25, 2), (26, 4), (27, 8)):
        if n < 1 << (8 * size):
            return bytes([major << 5 | info]) + n.to_bytes(size, "big")
    raise ValueError("too large")


def cbor(v) -> bytes:
    if v is None:
        return b"\xf6"
    if v is True:
        return b"\xf5"
    if v is False:
        return b"\xf4"
    if isinstance(v, int):
        return head(0, v) if v >= 0 else head(1, -1 - v)
    if isinstance(v, bytes):
        return head(2, len(v)) + v
    if isinstance(v, str):
        b = v.encode("utf-8")
        return head(3, len(b)) + b
    if isinstance(v, list):
        return head(4, len(v)) + b"".join(cbor(x) for x in v)
    if isinstance(v, dict):
        items = sorted((cbor(k), cbor(x)) for k, x in v.items())
        return head(5, len(items)) + b"".join(k + x for k, x in items)
    raise TypeError(type(v))


def b64url(b: bytes) -> str:
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def sha256(b: bytes) -> bytes:
    return hashlib.sha256(b).digest()


# ---- the test PKI ----------------------------------------------------------------------------------------------------

NOT_BEFORE = datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc)
NOT_AFTER = datetime.datetime(2036, 1, 1, tzinfo=datetime.timezone.utc)


def ed25519_key(label: str) -> ed25519.Ed25519PrivateKey:
    return ed25519.Ed25519PrivateKey.from_private_bytes(sha256(f"adam test key: {label}".encode()))


def p256_key(label: str) -> ec.EllipticCurvePrivateKey:
    order = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
    scalar = int.from_bytes(sha256(f"adam test key: {label}".encode()), "big") % (order - 1) + 1
    return ec.derive_private_key(scalar, ec.SECP256R1())


def name(common: str) -> x509.Name:
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, common)])


def certificate(subject: str, key, issuer: str, issuer_key, serial: int, ca: bool) -> x509.Certificate:
    builder = (
        x509.CertificateBuilder()
        .subject_name(name(subject))
        .issuer_name(name(issuer))
        .public_key(key.public_key())
        .serial_number(serial)
        .not_valid_before(NOT_BEFORE)
        .not_valid_after(NOT_AFTER)
        .add_extension(x509.BasicConstraints(ca=ca, path_length=None), critical=True)
    )
    # Every issuer here is an Ed25519 key: its signature is deterministic, so the DER (and the kid) is too.
    return builder.sign(issuer_key, None)


def pki():
    root_key = ed25519_key("root")
    root = certificate("adam test root", root_key, "adam test root", root_key, 1, True)
    device_key = ed25519_key("device")
    device = certificate("adam test device leaf", device_key, "adam test device leaf", device_key, 2, False)
    run_key = ed25519_key("run")
    run = certificate("adam test run leaf", run_key, "adam test root", root_key, 3, False)
    p256 = p256_key("p256")
    p256_leaf = certificate("adam test p256 leaf", p256, "adam test root", root_key, 4, False)
    return {
        "root": (None, [root]),
        "device-ed25519": (device_key, [device]),
        "run-ed25519": (run_key, [run, root]),
        "p256": (p256, [p256_leaf, root]),
    }


def der(cert: x509.Certificate) -> bytes:
    return cert.public_bytes(serialization.Encoding.DER)


def alg_of(key) -> int:
    return -19 if isinstance(key, ed25519.Ed25519PrivateKey) else -9


def sign(key, message: bytes) -> bytes:
    if isinstance(key, ed25519.Ed25519PrivateKey):
        return key.sign(message)
    r, s = decode_dss_signature(key.sign(message, ec.ECDSA(hashes.SHA256(), deterministic_signing=True)))
    return r.to_bytes(32, "big") + s.to_bytes(32, "big")


def check_signature(key, message: bytes, signature: bytes) -> None:
    public = key.public_key()
    if isinstance(key, ed25519.Ed25519PrivateKey):
        public.verify(signature, message)
    else:
        from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

        r, s = int.from_bytes(signature[:32], "big"), int.from_bytes(signature[32:], "big")
        public.verify(encode_dss_signature(r, s), message, ec.ECDSA(hashes.SHA256()))


# ---- the cases -------------------------------------------------------------------------------------------------------

BODY = (
    '{"model":"test-model","input":[{"role":"user","content":"Summarise the open pull requests of the example '
    'repository."}],"store":false,"stream":true}'
)
IAT = 1_800_000_000

HONEST = [
    {
        "id": "device",
        "description": "A device-style key: an Ed25519 leaf that signs itself. The prompt's nonce is the envelope's.",
        "key": "device-ed25519",
        "nonce": "0102030405060708",
        "request": {"run": "run-test-0001", "method": "POST", "path": "/v1/responses", "query": None, "body": BODY},
        "prompt_nonce": "a1a2a3a4a5a6a7a8",
    },
    {
        "id": "cloud",
        "description": "A cloud-style key: an Ed25519 run leaf issued by a test root. A query is signed as sent.",
        "key": "run-ed25519",
        "nonce": "1112131415161718",
        "request": {
            "run": "run-test-0002",
            "method": "POST",
            "path": "/v1/responses",
            "query": "api-version=1",
            "body": BODY,
        },
        "prompt_nonce": "b1b2b3b4b5b6b7b8",
    },
    {
        "id": "p256",
        "description": "A P-256 leaf (alg -9, r || s). adam signs with no such key: the case checks the bytes signed.",
        "key": "p256",
        "nonce": "2122232425262728",
        "request": {"run": "run-test-0003", "method": "POST", "path": "/v1/responses", "query": None, "body": BODY},
        "prompt_nonce": "c1c2c3c4c5c6c7c8",
    },
    {
        "id": "no-prompt",
        "description": "adam's own case: a run with no prompt signature writes null as the prompt's nonce.",
        "key": "device-ed25519",
        "nonce": "3132333435363738",
        "request": {"run": "run-test-0004", "method": "POST", "path": "/v1/responses", "query": None, "body": "{}"},
        "prompt_nonce": None,
    },
]


def external_aad(alg: int, request: dict, prompt_nonce) -> bytes:
    return cbor(
        [
            1,
            3,
            alg,
            request["run"],
            request["method"],
            request["path"],
            request["query"],
            sha256(request["body"].encode()),
            None if prompt_nonce is None else bytes.fromhex(prompt_nonce),
        ]
    )


def sig_structure(protected: bytes, aad: bytes) -> bytes:
    return cbor(["Signature1", protected, aad, b""])


def message(protected: bytes, unprotected: bytes = b"\xa0", payload: bytes = b"\xf6", signature=None) -> bytes:
    """The COSE_Sign1 array, from parts already encoded (so a case can put a wrong one in)."""
    return b"\x84" + head(2, len(protected)) + protected + unprotected + payload + signature


def honest_case(case: dict, keys: dict) -> dict:
    key, chain = keys[case["key"]]
    kid = sha256(der(chain[0]))[:8]
    alg = alg_of(key)
    protected = cbor({4: kid, 15: {6: IAT, 7: bytes.fromhex(case["nonce"])}})
    aad = external_aad(alg, case["request"], case["prompt_nonce"])
    tbs = sig_structure(protected, aad)
    signature = sign(key, tbs)
    check_signature(key, tbs, signature)
    return {
        "id": case["id"],
        "description": case["description"],
        "key": case["key"],
        "alg": alg,
        "kid": kid.hex(),
        "iat": IAT,
        "nonce": case["nonce"],
        "request": case["request"],
        "prompt_nonce": case["prompt_nonce"],
        "protected": protected.hex(),
        "external_aad": aad.hex(),
        "sig_structure": tbs.hex(),
        "signature": signature.hex(),
        "turn_signature": b64url(cbor([protected, {}, None, signature])),
    }


def refused_cases(keys: dict) -> list:
    """Each is signed validly by the device key over the `device` request: only its form is wrong (or, for `R-alg`,
    the algorithm it was signed under)."""
    key, chain = keys["device-ed25519"]
    kid = sha256(der(chain[0]))[:8]
    honest = HONEST[0]
    nonce = bytes.fromhex(honest["nonce"])
    aad = external_aad(-19, honest["request"], honest["prompt_nonce"])
    claims = cbor({6: IAT, 7: nonce})

    def signed(protected: bytes, aad: bytes = aad) -> bytes:
        return sign(key, sig_structure(protected, aad))

    def plain(protected: bytes, **parts) -> str:
        return b64url(message(protected, signature=cbor(signed(protected)), **parts))

    good = cbor({4: kid, 15: {6: IAT, 7: nonce}})
    out = [
        ("R1", "An explicit alg (1: -19) in the protected header, even the right one.", "malformed",
         plain(cbor({1: -19, 4: kid, 15: {6: IAT, 7: nonce}}))),
        ("R2", "An extra label (3, content type) in the protected header.", "malformed",
         plain(cbor({3: 0, 4: kid, 15: {6: IAT, 7: nonce}}))),
        ("R3", "Tag 18 (COSE_Sign1_Tagged) in front.", "malformed",
         b64url(b"\xd2" + message(good, signature=cbor(signed(good))))),
        ("R4", "The protected header's entries in the other order (15 before 4): not deterministic.", "malformed",
         plain(b"\xa2" + b"\x0f" + claims + b"\x04" + cbor(kid))),
        ("R5", "iat in an 8-byte head: not the shortest form.", "malformed",
         plain(b"\xa2\x04" + cbor(kid) + b"\x0f\xa2\x06\x1b" + IAT.to_bytes(8, "big") + b"\x07" + cbor(nonce))),
        ("R6", "A nonce of 7 bytes.", "malformed", plain(cbor({4: kid, 15: {6: IAT, 7: nonce[:7]}}))),
        ("R7", "A nonce of 9 bytes.", "malformed", plain(cbor({4: kid, 15: {6: IAT, 7: nonce + b"\x00"}}))),
        ("R8", "A kid of 9 bytes.", "malformed", plain(cbor({4: kid + b"\x00", 15: {6: IAT, 7: nonce}}))),
        ("R9", "A kid of 7 bytes.", "malformed", plain(cbor({4: kid[:7], 15: {6: IAT, 7: nonce}}))),
        ("R10", "A non-empty unprotected header.", "malformed", plain(good, unprotected=cbor({4: kid}))),
        ("R11", "An attached payload (an empty byte string) where it must be null.", "malformed",
         plain(good, payload=b"\x40")),
        ("R12", "The signature's length in a two-byte head: not the shortest form.", "malformed",
         b64url(message(good, signature=b"\x59\x00\x40" + signed(good)))),
        ("R13", "A negative iat.", "malformed", plain(cbor({4: kid, 15: {6: -1, 7: nonce}}))),
        ("R14", "A claim more (1, iss) in the CWT Claims.", "malformed",
         plain(cbor({4: kid, 15: {1: "x", 6: IAT, 7: nonce}}))),
        ("R15", "The honest message with base64 padding.", "malformed",
         b64url(message(good, signature=cbor(signed(good)))) + "="),
        ("R-alg", "Signed by the Ed25519 key over an external_aad that names -9: the key's type gives -19.", "invalid",
         b64url(message(good, signature=cbor(signed(good, external_aad(-9, honest["request"], honest["prompt_nonce"])))))),
    ]
    return [{"id": i, "description": d, "expect": e, "turn_signature": t} for i, d, e, t in out]


# ---- writing ---------------------------------------------------------------------------------------------------------


def pem_key(key) -> str:
    return BANNER + key.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()
    ).decode()


def pem_cert(cert: x509.Certificate) -> str:
    return BANNER + cert.public_bytes(serialization.Encoding.PEM).decode()


def files() -> dict:
    keys = pki()
    out = {}
    for stem, (key, chain) in keys.items():
        if key is not None:
            out[f"keys/{stem}.test-only.key.pem"] = pem_key(key)
        out[f"chain/{stem}.test-only.crt.pem"] = pem_cert(chain[0])
    document = {
        "test_only": True,
        "description": (
            "adam-rs turn-signature vectors (ADR 0068, amended 2026-12-01). TEST ONLY. Written by generate.py; do not "
            "edit. Every hex value is lowercase; `turn_signature` is the Turn-Signature header's value. `chains` lists "
            "each key's certificates, leaf first, as base64 DER; `kid` is the first 8 bytes of the SHA-256 of the leaf."
        ),
        "chains": {
            stem: [base64.b64encode(der(c)).decode() for c in chain] for stem, (_, chain) in keys.items() if stem != "root"
        },
        "cases": [honest_case(c, keys) for c in HONEST],
        "refused": refused_cases(keys),
    }
    out["turn-signatures.test-only.json"] = json.dumps(document, indent=2) + "\n"
    return out


def write(root: pathlib.Path) -> None:
    for rel, text in files().items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def main() -> int:
    if sys.argv[1:] == ["--check"]:
        with tempfile.TemporaryDirectory() as scratch:
            write(pathlib.Path(scratch))
            bad = 0
            for path in sorted(pathlib.Path(scratch).rglob("*")):
                if path.is_dir():
                    continue
                rel = path.relative_to(scratch)
                mine = HERE / rel
                want = path.read_text()
                have = mine.read_text() if mine.exists() else ""
                if want != have:
                    bad += 1
                    sys.stdout.writelines(difflib.unified_diff(have.splitlines(True), want.splitlines(True), str(rel), str(rel)))
            print("vectors are current" if not bad else f"{bad} file(s) differ: run python3 generate.py")
            return 1 if bad else 0
    if sys.argv[1:]:
        print(__doc__)
        return 2
    write(HERE)
    return 0


if __name__ == "__main__":
    sys.exit(main())
