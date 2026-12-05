#!/usr/bin/env python3
"""Independent wire and cryptographic checks for account-backed intent rotation."""
import struct
import subprocess
import tempfile
from pathlib import Path


def policy(suite, keys):
    return b"HOPPOL01" + struct.pack("<HH", suite, len(keys)) + b"".join(
        struct.pack("<HHIII", scheme, 0, size, size, len(key)) + key
        for scheme, size, key in keys
    )


def parse_policy(wire):
    if len(wire) < 12 or wire[:8] != b"HOPPOL01":
        raise ValueError("tag")
    suite, count = struct.unpack_from("<HH", wire, 8)
    if not suite or not count:
        raise ValueError("suite or count")
    at = 12
    keys = []
    for _ in range(count):
        if at + 16 > len(wire):
            raise ValueError("record")
        scheme, reserved, low, high, length = struct.unpack_from("<HHIII", wire, at)
        at += 16
        if not scheme or reserved or not low or low > high or not length or at + length > len(wire):
            raise ValueError("key")
        keys.append((scheme, low, high, wire[at:at + length]))
        at += length
    if at != len(wire):
        raise ValueError("trailing bytes")
    return suite, keys


def state(epoch, nonce, wire, capacity):
    if not epoch or len(wire) + 32 > capacity:
        raise ValueError("state")
    return (b"HOPAUT01" + struct.pack("<QQII", epoch, nonce, len(wire), 0) + wire).ljust(capacity, b"\x00")


def decode_state(wire):
    if len(wire) < 32 or wire[:8] != b"HOPAUT01":
        raise ValueError("state tag")
    epoch, nonce, length, reserved = struct.unpack_from("<QQII", wire, 8)
    if not epoch or reserved or length + 32 > len(wire):
        raise ValueError("state framing")
    suite, keys = parse_policy(wire[32:32 + length])
    return epoch, nonce, suite, keys


def intent(deployment, program, authority, suite, epoch, nonce, data):
    return (b"HOPPER-INTENT-V1" + deployment + program + authority + program
            + struct.pack("<HQQQQHI", suite, epoch, nonce, 0, 10, 1, len(data))
            + authority + b"\x01" + data)


def run(*args, check=True):
    result = subprocess.run(["openssl", *map(str, args)], capture_output=True)
    if check and result.returncode:
        raise RuntimeError(result.stderr.decode(errors="replace"))
    return result.returncode == 0


def generate(directory, algorithm, label):
    private = directory / (label + ".key")
    public = directory / (label + ".der")
    run("genpkey", "-algorithm", algorithm, "-out", private)
    run("pkey", "-in", private, "-pubout", "-outform", "DER", "-out", public)
    return private, public.read_bytes()


def sign(directory, key, message):
    data, sig = directory / "message", directory / "signature"
    data.write_bytes(message)
    run("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", data, "-out", sig)
    return sig.read_bytes()


def verify(directory, key, message, signature):
    data, sig, public = (directory / name for name in ("message", "signature", "public.der"))
    data.write_bytes(message)
    sig.write_bytes(signature)
    public.write_bytes(key)
    return run("pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER", "-inkey", public,
               "-in", data, "-sigfile", sig, check=False)


def main():
    deployment, program, authority = (bytes([i]) * 32 for i in (1, 2, 3))
    with tempfile.TemporaryDirectory() as path:
        directory = Path(path)
        classical, a = generate(directory, "ED25519", "old-a")
        quantum, b = generate(directory, "ML-DSA-44", "old-b")
        replacement, c = generate(directory, "ML-DSA-65", "new-c")
        old = policy(7, [(1, 64, a), (2, 2420, b)])
        new = policy(8, [(3, 3309, c)])
        initial = state(1, 0, old, 4096)
        data = b"HOPROT01" + new
        message = intent(deployment, program, authority, 7, 1, 0, data)
        signatures = [sign(directory, classical, message), sign(directory, quantum, message)]
        assert [len(s) for s in signatures] == [64, 2420]

        def rotate(current, action, signed, proofs, domain=deployment, expected=authority, allow=True):
            epoch, nonce, suite, keys = decode_state(current)
            if not action.startswith(b"HOPROT01") or epoch == 2**64 - 1 or nonce == 2**64 - 1:
                raise ValueError("rotation")
            candidate = action[8:]
            parse_policy(candidate)
            if len(candidate) + 32 > len(current) or signed != intent(domain, program, expected, suite, epoch, nonce, action):
                raise ValueError("action")
            if len(proofs) != len(keys) or any(not low <= len(sig) <= high for (_, low, high, _), sig in zip(keys, proofs)):
                raise ValueError("signature shape")
            if not all(verify(directory, key, signed, sig) for (_, _, _, key), sig in zip(keys, proofs)) or not allow:
                raise ValueError("authorization")
            return state(epoch + 1, nonce + 1, candidate, len(current))

        def refuse(*args, **kwargs):
            try:
                rotate(*args, **kwargs)
            except ValueError:
                return
            raise AssertionError("unauthorized rotation")

        for end in range(len(old)):
            try:
                parse_policy(old[:end])
            except ValueError:
                continue
            raise AssertionError("truncated policy accepted")
        print(f"Policy framing: {len(old)} truncations rejected")
        altered = data[:-1] + bytes([data[-1] ^ 1])
        refuse(initial, altered, message, signatures)
        refuse(initial, data, message, signatures[:1])
        refuse(initial, data, message, signatures[::-1])
        refuse(initial, data, message, [signatures[0], bytes([signatures[1][0] ^ 1]) + signatures[1][1:]])
        refuse(initial, data, message, [bytes([signatures[0][0] ^ 1]) + signatures[0][1:], signatures[1]])
        refuse(initial, data, message, signatures, domain=bytes(32))
        refuse(initial, data, message, signatures, expected=bytes(32))
        refuse(initial, data, message, signatures, allow=False)
        refuse(state(2**64 - 1, 0, old, 4096), data, message, signatures)
        refuse(state(1, 2**64 - 1, old, 4096), data, message, signatures)
        rotated = rotate(initial, data, message, signatures)
        assert decode_state(rotated)[:3] == (2, 1, 8)
        refuse(rotated, data, message, signatures)
        current = intent(deployment, program, authority, 8, 2, 1, data)
        assert verify(directory, c, current, sign(directory, replacement, current))
        print("Hybrid rotation: 11 refusal cases; new ML-DSA-65 key verified")


if __name__ == "__main__":
    main()
