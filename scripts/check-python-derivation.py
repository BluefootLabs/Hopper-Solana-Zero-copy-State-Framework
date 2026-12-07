#!/usr/bin/env python3
"""Check that a generated Python client finds the addresses Solana finds.

A program-derived address is the SHA-256 of its seeds, a bump, the program
and a marker, for the highest bump whose hash is not a point of the ed25519
curve. The generated Python module does that search itself, with `hashlib`
and Python's integers, so that it needs no Solana library. A search that is
wrong for one input in a thousand gives an account the program refuses, on
the one day those seeds come up.

`crates/hopper-runtime/tests/fixtures/program_address_vectors.txt` is a
table the Solana SDK wrote: addresses with their seeds and bumps, and byte
strings with whether each is a point. `cargo test -p hopper-runtime` holds
the SDK and Hopper's Rust search to it. This holds a generated module to
it, then lays out every instruction of the module with each derived account
left for the module to find.

    hopper compile --emit py hopper.manifest.json > client.py
    check-python-derivation.py client.py

Exits 1 on the first answer that differs.
"""
from __future__ import annotations

import argparse
import importlib.machinery
import importlib.util
import sys
from pathlib import Path

ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
TABLE = (
    Path(__file__).resolve().parent.parent
    / "crates/hopper-runtime/tests/fixtures/program_address_vectors.txt"
)


def load(path: Path):
    """The module at `path`, whatever its file is called."""
    name = "hopper_generated_client"
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(name, loader)
    module = importlib.util.module_from_spec(spec)
    # A dataclass looks its module up by name while the module runs.
    sys.modules[name] = module
    loader.exec_module(module)
    return module


def base58(raw: bytes) -> str:
    number = int.from_bytes(raw, "big")
    text = ""
    while number:
        number, digit = divmod(number, 58)
        text = ALPHABET[digit] + text
    return "1" * (len(raw) - len(raw.lstrip(b"\0"))) + text


def check_table(client, table: Path) -> tuple[int, int]:
    """Every line of the table, through the module's own search."""
    addresses = probes = 0
    for line in table.read_text(encoding="ascii").splitlines():
        if not line or line.startswith("#"):
            continue
        part = line.split()
        if part[0] == "pda":
            program = bytes.fromhex(part[1])
            seeds = [] if part[4] == "none" else [
                b"" if seed == "-" else bytes.fromhex(seed) for seed in part[4].split(",")
            ]
            want = (bytes.fromhex(part[3]), int(part[2]))
            # The program as bytes, and as the base58 text a wallet shows.
            for given in (program, base58(program)):
                found = client.find_program_address(seeds, given)
                if found != want:
                    sys.exit(
                        f"address differs\n  line  {line}\n"
                        f"  found {found[0].hex()} {found[1]}"
                    )
            addresses += 1
        elif part[0] == "curve":
            point = client._hopper_on_curve(bytes.fromhex(part[1]))
            if point != (part[2] == "1"):
                sys.exit(f"curve test differs\n  line  {line}\n  found {int(point)}")
            probes += 1
        else:
            sys.exit(f"not a line of the table: {line}")
    return addresses, probes


def passed(row: dict, key: bytes):
    """An address as a row takes it: bare, or with the first variant."""
    return (next(iter(row["variants"])), key) if "variants" in row else key


def check_builders(client) -> tuple[int, int]:
    """Each instruction laid out with its derived accounts left out.

    What `account_metas` derives is what `find_account` says for the same
    call, is off the curve, and comes back unchanged when it is passed.
    """
    program = bytes([9]) * 32
    builders = derived = 0
    for name in sorted(vars(client)):
        builder = getattr(client, name)
        order = getattr(builder, "ACCOUNT_ORDER", None)
        if not name.startswith("build_") or order is None:
            continue
        builders += 1
        accounts, args = {}, {}
        for n, (account, row) in enumerate(order):
            for seed in row.get("seeds", ()):
                if seed[0] == "arg":
                    # A negative number where the argument is signed.
                    args[seed[1]] = -3 if seed[4] else 3
            if "seeds" in row:
                # One that may be left out is derived when asked.
                if row.get("optional"):
                    accounts[account] = True
            elif "address" not in row and not row.get("program"):
                accounts[account] = passed(row, bytes([0x20 + n]) * 32)
        for group, shape in getattr(builder, "ACCOUNT_GROUPS", ()):
            keys = {
                account: passed(row, bytes([0x70]) * 32)
                for account, row in shape["accounts"]
                if "address" not in row
            }
            accounts[group] = [keys] * max(shape["min"], 1)
        metas = client.account_metas(builder, accounts, program_id=program, args=args)
        for (account, row), meta in zip(order, metas):
            if "seeds" not in row:
                continue
            derived += 1
            found = client.find_account(builder, account, accounts, program, args)
            again = client.account_metas(
                builder, {**accounts, account: meta[0]}, program_id=program, args=args
            )
            if meta[0] != found[0] or client._hopper_on_curve(meta[0]) or again != metas:
                sys.exit(f"{name}: {account} is not derived the same way twice")
    return builders, derived


def count(number: int, word: str) -> str:
    return f"{number} {word}" if number == 1 else f"{number} {word}s"


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Check a generated Python client's program-address search."
    )
    parser.add_argument("client", type=Path, help="the generated module")
    parser.add_argument("--table", type=Path, default=TABLE, help="the table to check against")
    options = parser.parse_args()

    client = load(options.client)
    if not hasattr(client, "find_program_address"):
        print(f"{options.client}: derives nothing, so there is nothing to check")
        return 0
    addresses, probes = check_table(client, options.table)
    builders, derived = check_builders(client)
    print(
        f"{options.client}: {addresses} addresses and {probes} curve tests match the table; "
        f"{count(derived, 'derived account')} in {count(builders, 'instruction')}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
