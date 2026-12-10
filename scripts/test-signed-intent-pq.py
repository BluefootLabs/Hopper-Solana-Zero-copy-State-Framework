#!/usr/bin/env python3
"""Independently sign Hopper's intent wire format with OpenSSL 3.5+."""

import hashlib
import struct
import subprocess
import tempfile
from pathlib import Path


def key(byte):
    return bytes([byte]) * 32


BASE = dict(
    deployment=key(1),
    authorizing_program=key(2),
    authority=key(3),
    target=key(4),
    suite=7,
    epoch=11,
    nonce=13,
    first_slot=17,
    last_slot=19,
    metas=((key(5), 1), (key(6), 2)),
    data=b"\x01\x02\x03",
)


def encode(**overrides):
    f = BASE | overrides
    return b"".join((
        b"HOPPER-INTENT-V1",
        f["deployment"], f["authorizing_program"], f["authority"], f["target"],
        struct.pack("<HQQQQHI", f["suite"], f["epoch"], f["nonce"],
                    f["first_slot"], f["last_slot"], len(f["metas"]), len(f["data"])),
        b"".join(address + bytes([flags]) for address, flags in f["metas"]),
        f["data"],
    ))


def encode_proof(message, signatures):
    return b"".join((
        b"HOPPRF01", struct.pack("<IHH", len(message), len(signatures), 0),
        message,
        *(struct.pack("<I", len(signature)) + signature for signature in signatures),
    ))


def decode_proof(wire, expected_count):
    view = memoryview(wire)
    if len(view) < 16 or view[:8] != b"HOPPRF01":
        raise ValueError("header")
    length, count, reserved = struct.unpack_from("<IHH", view, 8)
    if not expected_count or count != expected_count or reserved:
        raise ValueError("policy")
    end = 16 + length
    if length < 184 or end > len(view) or view[16:32] != b"HOPPER-INTENT-V1":
        raise ValueError("message")
    message = view[16:end]
    signatures = []
    for _ in range(count):
        if end + 4 > len(view):
            raise ValueError("signature length")
        size, = struct.unpack_from("<I", view, end)
        end += 4
        if not size or end + size > len(view):
            raise ValueError("signature bytes")
        signatures.append(view[end:end + size])
        end += size
    if end != len(view):
        raise ValueError("trailing bytes")
    return message, signatures


def check_proof_envelope(message, a, b, hybrid):
    wire = encode_proof(message, [a, b])
    assert len(wire) == 2761
    parsed, signatures = decode_proof(wire, 2)
    assert parsed.obj is wire and all(signature.obj is wire for signature in signatures)
    assert hybrid(*signatures, parsed)

    def refuse(candidate, count=2):
        try:
            decode_proof(candidate, count)
        except ValueError:
            return
        raise AssertionError("malformed envelope accepted")

    for end in range(len(wire)):
        refuse(wire[:end])
    for offset in (0, 8, 12, 14, 16, 16 + len(message), 16 + len(message) + 4 + len(a)):
        corrupt = bytearray(wire)
        corrupt[offset] ^= 0x80
        refuse(corrupt)
    refuse(wire + b"\x00")
    refuse(wire, 1)
    refuse(wire, 0)
    print(f"Proof framing: {len(wire) + 10} malformed envelopes refused")

    for changed in (
        encode_proof(message[:-1] + bytes([message[-1] ^ 1]), [a, b]),
        encode_proof(message, [bytes([a[0] ^ 1]) + a[1:], b]),
        encode_proof(message, [a, bytes([b[0] ^ 1]) + b[1:]]),
        encode_proof(message, [b, a]),
    ):
        parsed, signatures = decode_proof(changed, 2)
        assert not hybrid(*signatures, parsed)
    print("Proof signatures: 4 well-framed tampered proofs refused")


def openssl(*args, check=True):
    result = subprocess.run(["openssl", *map(str, args)], capture_output=True)
    if check and result.returncode:
        raise RuntimeError(result.stderr.decode(errors="replace"))
    return result.returncode == 0


def generate(directory, algorithm, label):
    private = directory / f"{label}.key"
    public = directory / f"{label}.pub"
    openssl("genpkey", "-algorithm", algorithm, "-out", private)
    openssl("pkey", "-in", private, "-pubout", "-out", public)
    return private, public


def sign(directory, private, message, label):
    data = directory / "message"
    signature = directory / f"{label}.sig"
    data.write_bytes(message)
    openssl("pkeyutl", "-sign", "-rawin", "-inkey", private,
            "-in", data, "-out", signature)
    return signature.read_bytes()


def verify(directory, public, message, signature):
    data = directory / "message"
    sig = directory / "signature"
    data.write_bytes(message)
    sig.write_bytes(signature)
    return openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
                   "-in", data, "-sigfile", sig, check=False)


def main():
    golden = encode()
    assert len(golden) == 253
    assert hashlib.sha256(golden).hexdigest() == (
        "a098e6e0c16dd64c1c41cbf8fabecb92642c466141ccbf4939d28019c670886d"
    )
    changes = [
        {"deployment": key(9)}, {"authorizing_program": key(9)},
        {"authority": key(9)}, {"target": key(9)}, {"epoch": 12},
        {"nonce": 14}, {"first_slot": 18}, {"last_slot": 20},
        {"metas": tuple(reversed(BASE["metas"]))},
        {"metas": ((key(5), 0), (key(6), 2))},
        {"metas": ((key(5), 1), (key(6), 0))},
        {"metas": ((key(5), 1), (key(5), 1))},
        {"metas": BASE["metas"][:1]},
        {"data": b"\x01\x02\x04"}, {"data": b"\x01\x02"},
        {"data": BASE["data"] + b"\x00"},
    ]
    with tempfile.TemporaryDirectory() as temporary:
        directory = Path(temporary)
        for suite, (algorithm, size) in enumerate((
            ("ML-DSA-44", 2420), ("ML-DSA-65", 3309),
            ("ML-DSA-87", 4627), ("SLH-DSA-SHA2-128s", 7856),
        ), start=1):
            private, public = generate(directory, algorithm, "authority")
            _, foreign = generate(directory, algorithm, "foreign")
            message = encode(suite=suite)
            signature = sign(directory, private, message, "valid")
            assert len(signature) == size
            assert verify(directory, public, message, signature)
            for change in changes + [{"suite": suite + 1}]:
                assert not verify(directory, public, encode(**({"suite": suite} | change)), signature), (algorithm, change)
            assert not verify(directory, foreign, message, signature)
            altered = bytes([signature[0] ^ 1]) + signature[1:]
            assert not verify(directory, public, message, altered)
            assert not verify(directory, public, message, signature[:-1])
            print(f"{algorithm}: {size} bytes; 20 refusal cases passed")

        classical, classical_pub = generate(directory, "ED25519", "classical")
        quantum, quantum_pub = generate(directory, "ML-DSA-44", "quantum")
        message = encode(suite=5)
        a = sign(directory, classical, message, "classical")
        b = sign(directory, quantum, message, "quantum")

        def hybrid(a_sig, b_sig, payload):
            return (verify(directory, classical_pub, payload, a_sig)
                    and verify(directory, quantum_pub, payload, b_sig))

        assert hybrid(a, b, message)
        assert not hybrid(a, b[:-1], message)
        assert not hybrid(a[:-1], b, message)
        assert not hybrid(a, b, encode(suite=5, nonce=14))
        assert not hybrid(a, b, encode(suite=1))
        print("Ed25519 + ML-DSA-44: both signatures required; 4 refusal cases passed")
        check_proof_envelope(message, a, b, hybrid)


if __name__ == "__main__":
    main()
