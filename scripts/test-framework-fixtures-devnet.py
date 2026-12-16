#!/usr/bin/env python3
"""Run the framework-comparison fixtures on public devnet.

Deploys the seven Hopper programs `scripts/bench-framework-comparison.py`
measures as sBPF v3 (hello world on the raw layer and with `#[program]`,
and the PDA counter raw, with a hashed address, with its seeds stored at a
canonical bump, at any bump, and with a quoted balance) as fresh programs.
Each local ELF has to be the one `results.json` recorded, and each deployed
program has to equal it before and after the run.

Every counter is created and incremented twice with every byte of its
account checked. The refusals the compiled tests make are made again on
the cluster, each with the account compared before and after, and so are
the checks only a cluster can make: a quoted balance below rent exemption
is refused by the runtime when the transaction ends, an address that was
sent lamports first is still created, and a version 1 transaction runs the
same instruction for the same compute units.

Compute units are recorded next to the Mollusk figure for the same ELF.
The hello and increment instructions have to match it. Creation is
recorded with its difference, because it reads the cluster's Rent sysvar.
The canonical row searches for its bump, so its program is deployed at an
address where the payer's canonical bump is the one the Mollusk run
searched to, and its creation has to match as well.

Build the ELFs first with `scripts/bench-framework-comparison.py` (they land
in `bench/framework-comparison/results/sbf/v3`). Keypairs and output stay
under ignored target/. Only the explicit public devnet endpoint is used.
This spends devnet SOL on deployments and fees.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import re
import runpy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
H = runpy.run_path(str(ROOT / "scripts/test-runtime-gate-devnet.py"))
run, rpc, finalize = (H[k] for k in ("run", "rpc", "finalize"))
RPC, GENESIS, SYSTEM = (H[k] for k in ("RPC", "GENESIS", "SYSTEM"))

HELLO_LOG = "Program log: Hello, Solana!"
SEED = b"counter"
# The authority the benchmark verifier creates its counter for.
VM_AUTHORITY = bytes([1] * 32)
# The discriminator every layout that declares its seeds carries.
SEEDED_DISC = 0x5D

HEADER_LENGTHS = (0, 9, 10, 11, 12, 16)


def counter_layout(name: str, size: int) -> dict[str, object]:
    """Resolve the layout of the measured ELF before any deployment.

    `disc` is the byte that leads the account, `bump` where the bump is
    kept, and `tag` where a final tag closes the account. A layout with no
    header has no `disc`. One that is bound to its address (`bound`) stores
    nothing that names it, and one that stores its seeds keeps no bump and
    has the `tag`."""
    if name == "counter-raw":
        if size != 10:
            raise ValueError(f"{name}: unexpected account size {size}")
        return {"size": 10, "disc": 1, "bump": 1, "count": 2}
    hashed = name == "counter-hashed"
    if not hashed and size == 41:
        return {"size": 41, "count": 0, "authority": 8, "tag": 40}
    header = size - (9 if hashed else 41)
    if header not in HEADER_LENGTHS:
        raise ValueError(f"{name}: unsupported header length {header}")
    if hashed and header == 0:
        return {"size": 9, "bump": 0, "count": 1, "bound": True}
    if hashed:
        return {"size": size, "disc": 0x49 if header == 9 else 1, "bump": header, "count": header + 1}
    return {"size": size, "disc": SEEDED_DISC, "bump": size - 1, "count": header, "authority": header + 8}


def bound_seed(elf: bytes, word: bytes) -> bytes:
    """The first seed of a layout bound to its address: the word and the
    layout's eight fingerprint bytes, one constant in the program."""
    at = elf.find(word)
    if at < 0 or elf.find(word, at + 1) >= 0:
        raise ValueError(f"expected the seed word {word!r} once in the ELF")
    return elf[at:at + len(word) + 8]


# Name, ELF stem, measured row, kind and creation options.
FIXTURES = [
    ("hello-raw", "hello_hopper_substrate", "Hopper (substrate, sBPFv3)", "hello", None),
    ("hello-framework", "hello_hopper", "Hopper (macro, sBPFv3)", "hello", None),
    ("counter-raw", "counter_hopper_substrate", "Hopper (substrate, sBPFv3)", "counter",
     {}),
    ("counter-hashed", "counter_hopper", "Hopper (macro, sBPFv3)", "counter",
     {}),
    ("counter-seeded", "counter_hopper_seeded", "Hopper (macro, stored seeds, sBPFv3)", "counter",
     {"canonical": True}),
    ("counter-seeded-any", "counter_hopper_seeded_any", "Hopper (macro, stored seeds, any bump, sBPFv3)", "counter",
     {"any_bump": True}),
    ("counter-quoted", "counter_hopper_quoted",
     "Hopper (macro, stored seeds, any bump, quoted rent, sBPFv3)", "counter",
     {"quoted": True}),
]

B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
P = 2**255 - 19
D = (-121665 * pow(121666, P - 2, P)) % P


def canonical_bump(seeds: list[bytes], program: bytes) -> int:
    """The highest bump at which `seeds` derive an address under `program`."""
    return next(bump for bump in range(255, 0, -1) if derive(seeds, bump, program) is not None)


def b58decode(text: str) -> bytes:
    value = 0
    for char in text:
        value = value * 58 + B58.index(char)
    body = value.to_bytes((value.bit_length() + 7) // 8, "big")
    return b"\x00" * (len(text) - len(text.lstrip("1"))) + body


def b58encode(data: bytes) -> str:
    value = int.from_bytes(data, "big")
    out = ""
    while value:
        value, digit = divmod(value, 58)
        out = B58[digit] + out
    return "1" * (len(data) - len(data.lstrip(b"\x00"))) + out


def on_curve(point: bytes) -> bool:
    """Whether 32 bytes decompress to an ed25519 point, as the runtime tests."""
    y = int.from_bytes(point, "little") & ((1 << 255) - 1)
    u = (y * y - 1) % P
    v = (D * y * y + 1) % P
    x2 = u * pow(v, P - 2, P) % P
    return x2 == 0 or pow(x2, (P - 1) // 2, P) == 1


def derive(seeds: list[bytes], bump: int, program: bytes) -> bytes | None:
    """The address `seeds` and `bump` derive under `program`, if it is one."""
    digest = hashlib.sha256(b"".join(seeds) + bytes([bump]) + program + b"ProgramDerivedAddress").digest()
    return None if on_curve(digest) else digest


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--payer", type=Path, required=True)
    parser.add_argument("--hopper", type=Path, required=True)
    parser.add_argument("--sbf-dir", type=Path, default=ROOT / "bench/framework-comparison/results/sbf/v3")
    parser.add_argument("--results", type=Path,
                        default=ROOT / "bench/framework-comparison/results/results.json")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--fixture", choices=[row[0] for row in FIXTURES], action="append",
                        help="run a named fixture (repeatable, defaults to all seven)")
    args = parser.parse_args()
    fixtures = [row for row in FIXTURES if not args.fixture or row[0] in args.fixture]
    out = args.out.resolve()
    if not out.is_relative_to(ROOT / "target"):
        raise RuntimeError("output must stay under ignored target/")
    if rpc("getGenesisHash", []) != GENESIS:
        raise RuntimeError("public endpoint did not return the devnet genesis")
    if run(["git", "status", "--porcelain"]).strip():
        raise RuntimeError("commit source before capturing live evidence")
    source = run(["git", "rev-parse", "HEAD"]).strip()

    # The local ELFs have to be the ones the benchmark measured.
    results = json.loads(args.results.read_text(encoding="utf-8"))
    measured: dict[str, dict] = {}
    layouts = {}
    for name, stem, label, kind, options in fixtures:
        rows = [row for row in results[kind] if row["label"] == label]
        if len(rows) != 1:
            raise RuntimeError(f"{name}: results.json has no single row `{label}`")
        row = rows[0]
        elf = (args.sbf_dir / f"{stem}.so").read_bytes()
        if row.get("so") != f"{stem}.so" or row.get("elf_sha256") != sha256(elf):
            raise RuntimeError(f"{name}: the local ELF is not the one results.json measured; rebuild first")
        if kind == "counter":
            layouts[name] = counter_layout(name, row["account_size"]) | options
            if layouts[name].get("bound"):
                layouts[name]["seed"] = bound_seed(elf, SEED)
        measured[name] = row

    out.mkdir(parents=True, exist_ok=False)
    keys = out / "keys"
    keys.mkdir()
    payer = run(["solana-keygen", "pubkey", str(args.payer)]).strip()
    payer_bytes = b58decode(payer)
    transactions: list[dict] = []
    checks: list[str] = []
    mismatches: list[str] = []

    def write(name: str, value: object) -> None:
        (out / name).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def keypair(name: str) -> tuple[Path, str]:
        path = keys / f"{name}.json"
        run(["solana-keygen", "new", "--no-bip39-passphrase", "--silent", "--force", "--outfile", str(path)])
        return path, run(["solana-keygen", "pubkey", str(path)]).strip()

    def account(address: str, slot: int) -> dict | None:
        return rpc("getMultipleAccounts", [[address], {"encoding": "base64", "commitment": "finalized",
                                                       "minContextSlot": slot}])["value"][0]

    last_slot = 0

    def send(name: str, program: str, accounts: list[str], data: bytes, *, signers: list[Path] = (),
             refused: object = None, extra: list[str] = ()) -> dict:
        """Send one instruction. `refused` is the error the cluster has to
        report; such a transaction is landed without preflight so the refusal
        is on the record."""
        nonlocal last_slot
        command = [str(args.hopper), "tx", "send", "--program", program,
                   "--keypair", str(args.payer), "--rpc", RPC, "--data", data.hex(), *extra]
        for spec in accounts:
            command += ["--account", spec]
        for signer in signers:
            command += ["--signer", str(signer)]
        if refused is not None:
            command += ["--allow-failure"]
        output = run(command)
        (out / f"{name}.log").write_text(output, encoding="utf-8")
        match = re.search(r"^signature\s*:\s*(\w+)", output, re.MULTILINE)
        if match is None:
            raise RuntimeError(f"{name}: the sender returned no signature")
        tx = finalize(match[1])
        write(f"{name}.transaction.json", tx)
        record = {"name": name, "signature": match[1], "slot": tx["slot"],
                  "error": tx["meta"]["err"], "computeUnits": tx["meta"].get("computeUnitsConsumed")}
        transactions.append(record)
        last_slot = max(last_slot, tx["slot"])
        if record["error"] != refused:
            raise RuntimeError(f"{name}: expected {refused}, the cluster reported {record['error']}")
        outcome = "finalized" if refused is None else f"refused with {json.dumps(refused)}"
        print(f"{name}: {outcome}, {record['computeUnits']} CU", flush=True)
        return tx

    def refusal(name: str, program: str, accounts: list[str], data: bytes, watched: str, error: object,
                signers: list[Path] = ()) -> None:
        """A refused instruction leaves the watched account as it was."""
        before = account(watched, last_slot)
        tx = send(name, program, accounts, data, signers=signers, refused=error)
        after = account(watched, tx["slot"])
        if before != after:
            raise RuntimeError(f"{name}: a refused instruction changed {watched}")
        checks.append(f"{name}: refused with {json.dumps(error)}, account unchanged")

    def compare(name: str, step: str, column: str, units: int, exact: bool) -> None:
        local = measured[name][column]
        transactions[-1]["molluskComputeUnits"] = local
        if units != local:
            line = f"{name} {step}: {units} CU on devnet, {local} in Mollusk"
            if exact:
                mismatches.append(line)
            else:
                checks.append(line + " (creation reads the cluster's rent)")
        else:
            checks.append(f"{name} {step}: {units} CU, the Mollusk figure")

    # Deploy every fixture fresh and check the bytes on chain.
    programs: dict[str, dict] = {}
    for name, stem, label, _, _ in fixtures:
        elf_path = args.sbf_dir / f"{stem}.so"
        elf = elf_path.read_bytes()
        key_path, program_id = keypair(name)
        if layouts.get(name, {}).get("canonical"):
            # Creation searches down from bump 255. At an address where the
            # payer's canonical bump is the one the Mollusk run searched to,
            # the two creations do the same work.
            seed = layouts[name].get("seed", SEED)
            wanted = canonical_bump([seed, VM_AUTHORITY], b58decode(results["program_ids"]["counter"]))
            tries = 1
            while canonical_bump([seed, payer_bytes], b58decode(program_id)) != wanted:
                if tries == 4096:
                    raise RuntimeError(f"{name}: no program address with canonical bump {wanted} in {tries} tries")
                key_path, program_id = keypair(name)
                tries += 1
            layouts[name]["matched_bump"] = wanted
            checks.append(f"{name}: program address {tries} of the ones tried gives the payer canonical bump "
                          f"{wanted}, the bump the Mollusk run searched to")
        deploy = json.loads(run(["solana", "program", "deploy", str(elf_path), "--program-id", str(key_path),
                                 "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized",
                                 "--use-rpc", "--max-len", str(len(elf)), "--output", "json"]))
        write(f"deploy-{name}.json", deploy)
        programs[name] = {"id": program_id, "elf": stem + ".so", "bytes": len(elf), "elfSha256": sha256(elf),
                          "resultsRow": label, "deploySignature": deploy.get("signature")}
        print(f"deployed {name}: {program_id}", flush=True)

    def verify_deployments(phase: str) -> None:
        for name, stem, _, _, _ in fixtures:
            dump = out / f"{phase}-{name}-onchain.so"
            run(["solana", "program", "dump", programs[name]["id"], str(dump), "--url", RPC,
                 "--keypair", str(args.payer), "--commitment", "finalized"])
            if dump.read_bytes() != (args.sbf_dir / f"{stem}.so").read_bytes():
                raise RuntimeError(f"{name}: the deployed program does not equal the local ELF")
        checks.append(f"{phase} the run: every deployed program equals the ELF results.json measured")

    verify_deployments("before")
    stranger_path, stranger = keypair("stranger")

    for name, _, _, kind, _ in fixtures:
        program_id = programs[name]["id"]
        program_bytes = b58decode(program_id)
        if kind == "hello":
            # One readonly signer, as the benchmark verifier passes. The raw
            # program ignores its data; the framework program dispatches on
            # discriminator 0.
            tx = send(name, program_id, ["payer:s"], b"\x00")
            if HELLO_LOG not in tx["meta"]["logMessages"]:
                raise RuntimeError(f"{name}: no hello log line")
            checks.append(f"{name}: logged `Hello, Solana!`")
            compare(name, "hello", "hello", tx["meta"]["computeUnitsConsumed"], exact=True)
            continue

        # The canonical bump and the next lower bump that derives an address.
        layout = layouts[name]
        first_seed = layout.get("seed", SEED)
        valid = [(bump, derive([first_seed, payer_bytes], bump, program_bytes)) for bump in range(255, 0, -1)]
        valid = [(bump, address) for bump, address in valid if address is not None]
        (bump, counter_bytes), (lower_bump, lower_bytes) = valid[0], valid[1]
        counter, lower = b58encode(counter_bytes), b58encode(lower_bytes)
        programs[name].update({"counter": counter, "bump": bump})
        if "seed" in layout:
            programs[name]["firstSeed"] = first_seed.hex()
        size = layout["size"]
        minimum = rpc("getMinimumBalanceForRentExemption", [size])
        quoted = layout.get("quoted", False)
        framework = name != "counter-raw"

        def create_data(with_bump: int, rent: int | None = None) -> bytes:
            data = bytes([0, with_bump])
            return data + rent.to_bytes(8, "little") if quoted else data

        def expect(address: str, with_bump: int, slot: int, count: int, step: str, lamports: int | None) -> None:
            value = account(address, slot)
            if value is None or value["owner"] != program_id:
                raise RuntimeError(f"{name} {step}: the counter is missing or not owned by the program")
            data = base64.b64decode(value["data"][0])
            if len(data) != size:
                raise RuntimeError(f"{name} {step}: wrong size")
            detail = f"{size} bytes"
            if "disc" in layout:
                if data[0] != layout["disc"]:
                    raise RuntimeError(f"{name} {step}: wrong discriminator")
                detail += f", discriminator {layout['disc']:#04x}"
            else:
                detail += ", no header"
            if "tag" in layout:
                # The high bit and six bits of the layout's fingerprint.
                if data[layout["tag"]] & 0xC0 != 0x80:
                    raise RuntimeError(f"{name} {step}: the account does not close with a final tag")
                detail += f", final tag {data[layout['tag']]:#04x}"
            if "bump" in layout:
                if data[layout["bump"]] != with_bump:
                    raise RuntimeError(f"{name} {step}: wrong bump")
                detail += f", bump {with_bump}"
            if int.from_bytes(data[layout["count"]:layout["count"] + 8], "little") != count:
                raise RuntimeError(f"{name} {step}: wrong count")
            detail += f", count {count}"
            if "authority" in layout:
                if data[layout["authority"]:layout["authority"] + 32] != payer_bytes:
                    raise RuntimeError(f"{name} {step}: the stored authority is not the payer")
                detail += ", stored authority is the payer"
            if lamports is not None:
                if value["lamports"] != lamports:
                    raise RuntimeError(f"{name} {step}: holds {value['lamports']} lamports, expected {lamports}")
                detail += f", {lamports} lamports"
            checks.append(f"{name} {step}: {detail}")

        create_accounts = ["payer:sw", f"{counter}:w", SYSTEM]

        if layout.get("canonical"):
            # A lower bump derives a valid address too. A layout that
            # requires the canonical bump creates nothing there.
            refusal(f"{name}-create-below-canonical", program_id, ["payer:sw", f"{lower}:w", SYSTEM],
                    create_data(lower_bump), lower, {"InstructionError": [0, "InvalidSeeds"]})

        if quoted:
            # Zero is refused by the program. One lamport short is accepted by
            # the program and refused by the runtime when the transaction ends.
            refusal(f"{name}-create-quote-zero", program_id, create_accounts, create_data(bump, 0), counter,
                    {"InstructionError": [0, "AccountNotRentExempt"]})
            before = account(counter, last_slot)
            tx = send(f"{name}-create-quote-short", program_id, create_accounts, create_data(bump, minimum - 1),
                      refused={"InsufficientFundsForRent": {"account_index": 1}})
            if account(counter, tx["slot"]) != before:
                raise RuntimeError(f"{name}: an underfunded creation left an account")
            checks.append(f"{name}: a quote one lamport below the minimum is refused by the runtime, "
                          "nothing is created")
            tx = send(f"{name}-create", program_id, create_accounts, create_data(bump, minimum))
        else:
            tx = send(f"{name}-create", program_id, create_accounts, create_data(bump))
        expect(counter, bump, tx["slot"], 0, "create", minimum)
        compare(name, "create", "initialize", tx["meta"]["computeUnitsConsumed"],
                exact="matched_bump" in layout)

        for n in (1, 2):
            tx = send(f"{name}-increment-{n}", program_id, ["payer:s", f"{counter}:w"], b"\x01")
            expect(counter, bump, tx["slot"], n, f"increment {n}", minimum)
            compare(name, f"increment {n}", "increment", tx["meta"]["computeUnitsConsumed"], exact=True)

        # Another signer does not reach this counter.
        refusal(f"{name}-increment-stranger", program_id, [f"{stranger}:s", f"{counter}:w"], b"\x01", counter,
                {"InstructionError": [0, "InvalidSeeds"]}, signers=[stranger_path])
        if framework:
            # A second creation is refused before the System program is asked.
            refusal(f"{name}-create-again", program_id, create_accounts,
                    create_data(bump, minimum) if quoted else create_data(bump), counter,
                    {"InstructionError": [0, "AccountAlreadyInitialized"]})

        if layout.get("any_bump"):
            # `any_bump` takes the caller's bump: a second counter for the
            # same authority at the next lower bump that derives an address.
            # Lamports sent to that address first do not block the creation.
            # This counter's creation is not compared with Mollusk, so the
            # prefunded path is exercised here and the compared creations
            # all start from an empty address.
            prefund = rpc("getMinimumBalanceForRentExemption", [0])
            if prefund >= minimum:
                raise RuntimeError("the prefund has to be below the counter's minimum")
            sent = run(["solana", "transfer", lower, f"{prefund / 1e9:.9f}", "--allow-unfunded-recipient",
                        "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized"])
            signature = re.search(r"Signature:\s*(\w+)", sent)
            if signature is None:
                raise RuntimeError(f"{name}: the prefund transfer returned no signature")
            tx = finalize(signature[1])
            write(f"{name}-prefund.transaction.json", tx)
            transactions.append({"name": f"{name}-prefund", "signature": signature[1], "slot": tx["slot"],
                                 "error": tx["meta"]["err"],
                                 "computeUnits": tx["meta"].get("computeUnitsConsumed")})
            last_slot = max(last_slot, tx["slot"])
            checks.append(f"{name}: {prefund} lamports sent to the second counter's address before it exists, "
                          f"{minimum - prefund} left for the payer to add")
            tx = send(f"{name}-create-lower-bump", program_id, ["payer:sw", f"{lower}:w", SYSTEM],
                      create_data(lower_bump))
            expect(lower, lower_bump, tx["slot"], 0, "create at a lower bump", minimum)
            # A version 1 transaction runs the same instruction.
            tx = send(f"{name}-increment-v1", program_id, ["payer:s", f"{counter}:w"], b"\x01",
                      extra=["--v1", "--compute-limit", "1000"])
            if str(tx.get("version")) != "1":
                raise RuntimeError(f"{name}: the transaction was not version 1, got {tx.get('version')}")
            expect(counter, bump, tx["slot"], 3, "increment in a version 1 transaction", minimum)
            compare(name, "increment in a version 1 transaction", "increment",
                    tx["meta"]["computeUnitsConsumed"], exact=True)

    verify_deployments("after")
    if run(["git", "rev-parse", "HEAD"]).strip() != source or run(["git", "status", "--porcelain"]).strip():
        raise RuntimeError("source changed during capture")
    write("receipt.json", {
        "schema": "hopper.framework-fixtures-devnet.v2",
        "rpc": RPC,
        "genesisHash": GENESIS,
        "sourceCommit": source,
        "resultsSourceCommit": results.get("source_commit"),
        "resultsGenerated": results.get("generated"),
        "payer": payer,
        "programs": programs,
        "transactions": transactions,
        "checks": checks,
        "computeUnitMismatches": mismatches,
    })
    print(f"{len(transactions)} transactions, {len(checks)} checks", flush=True)
    if mismatches:
        raise SystemExit("compute units differ from Mollusk:\n" + "\n".join(mismatches))


if __name__ == "__main__":
    main()
