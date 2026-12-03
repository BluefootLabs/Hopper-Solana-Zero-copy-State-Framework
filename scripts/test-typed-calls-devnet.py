#!/usr/bin/env python3
"""Run the typed-call fixtures on public devnet.

Deploys the desk at the address the client's `declare_program!` names, a
second copy of the desk at a fresh address, and the client, then has the
client call the desk through the generated `cpi` module. Every value the
client hands back is read from the transaction's return data and compared
with what the desk computes, and every refusal the compiled tests make is
made again: a pinned call given another deployment, and return data that is
missing, set by another program, too short, too long or not a `bool`.

The client also opens its own ledger account and lends it to two calls
while it holds it, which is how the held-account path runs on a cluster.

Build the ELFs first:
  cargo build-sbf --arch v3 --manifest-path bench/typed-calls/desk/Cargo.toml \
    --sbf-out-dir target/typed-calls -- --locked
  cargo build-sbf --arch v3 --manifest-path bench/typed-calls/client/Cargo.toml \
    --sbf-out-dir target/typed-calls -- --locked
`--desk-keypair` is the keypair of the declared desk address. It is needed
the first time and whenever the desk's bytes change; a desk that is already
deployed there with the same bytes is used as it is. Keypairs and output
stay under ignored target/. Only the explicit public devnet endpoint is
used. This spends devnet SOL on deployments and fees.
"""
from __future__ import annotations

import argparse
import base64
import json
import re
import runpy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
F = runpy.run_path(str(ROOT / "scripts/test-framework-fixtures-devnet.py"))
run, rpc, finalize = (F[k] for k in ("run", "rpc", "finalize"))
b58decode, sha256 = F["b58decode"], F["sha256"]
RPC, GENESIS, SYSTEM = (F[k] for k in ("RPC", "GENESIS", "SYSTEM"))

CLIENT_SOURCE = ROOT / "bench/typed-calls/client/src/lib.rs"
LEDGER_LEN = 24


def err(name: str) -> dict:
    return {"InstructionError": [0, name]}


def u64(value: int) -> bytes:
    return value.to_bytes(8, "little")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--payer", type=Path, required=True)
    parser.add_argument("--hopper", type=Path, required=True)
    parser.add_argument("--sbf-dir", type=Path, required=True)
    parser.add_argument("--desk-keypair", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    if not out.is_relative_to(ROOT / "target"):
        raise RuntimeError("output must stay under ignored target/")
    if rpc("getGenesisHash", []) != GENESIS:
        raise RuntimeError("public endpoint did not return the devnet genesis")
    if run(["git", "status", "--porcelain"]).strip():
        raise RuntimeError("commit source before capturing live evidence")
    source = run(["git", "rev-parse", "HEAD"]).strip()

    declared = re.search(r'"interfaces/desk\.json",\s*id = "(\w+)"', CLIENT_SOURCE.read_text(encoding="utf-8"))
    if declared is None:
        raise RuntimeError("the client source names no desk address")
    desk = declared[1]
    if run(["solana-keygen", "pubkey", str(args.desk_keypair)]).strip() != desk:
        raise RuntimeError("--desk-keypair is not the address the client declares")
    desk_elf_path = args.sbf_dir / "hopper_typed_calls_desk.so"
    client_elf_path = args.sbf_dir / "hopper_typed_calls_client.so"
    desk_elf, client_elf = desk_elf_path.read_bytes(), client_elf_path.read_bytes()

    out.mkdir(parents=True, exist_ok=False)
    keys = out / "keys"
    keys.mkdir()
    payer = run(["solana-keygen", "pubkey", str(args.payer)]).strip()
    transactions: list[dict] = []
    checks: list[str] = []
    last_slot = 0

    def write(name: str, value: object) -> None:
        (out / name).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def keypair(name: str) -> tuple[Path, str]:
        path = keys / f"{name}.json"
        run(["solana-keygen", "new", "--no-bip39-passphrase", "--silent", "--outfile", str(path)])
        return path, run(["solana-keygen", "pubkey", str(path)]).strip()

    def account(address: str, slot: int | None = None) -> dict | None:
        return rpc("getMultipleAccounts", [[address], {
            "encoding": "base64", "commitment": "finalized",
            "minContextSlot": last_slot if slot is None else slot}])["value"][0]

    def dump(program: str, name: str) -> bytes | None:
        """The bytes deployed at `program`, or None when nothing is."""
        if account(program) is None:
            return None
        path = out / name
        run(["solana", "program", "dump", program, str(path), "--url", RPC,
             "--keypair", str(args.payer), "--commitment", "finalized"])
        return path.read_bytes()

    def deploy(name: str, elf_path: Path, key: Path) -> dict:
        receipt = json.loads(run(["solana", "program", "deploy", str(elf_path), "--program-id", str(key),
                                  "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized",
                                  "--output", "json"]))
        write(f"deploy-{name}.json", receipt)
        return receipt

    # The desk at its declared address: used as it is when its bytes are
    # already the local ELF, deployed or upgraded otherwise.
    programs: dict[str, dict] = {}
    existing = dump(desk, "existing-desk-onchain.so")
    if existing == desk_elf:
        programs["desk"] = {"id": desk, "deployed": "already there with the local ELF's bytes"}
    else:
        receipt = deploy("desk", desk_elf_path, args.desk_keypair)
        programs["desk"] = {"id": desk, "deploySignature": receipt.get("signature")}
    other_key, other_desk = keypair("other-desk")
    programs["other-desk"] = {"id": other_desk,
                              "deploySignature": deploy("other-desk", desk_elf_path, other_key).get("signature")}
    client_key, client = keypair("client")
    programs["client"] = {"id": client,
                          "deploySignature": deploy("client", client_elf_path, client_key).get("signature")}
    for name, elf in (("desk", desk_elf), ("other-desk", desk_elf), ("client", client_elf)):
        programs[name].update({"bytes": len(elf), "elfSha256": sha256(elf)})
        print(f"{name}: {programs[name]['id']}", flush=True)

    def verify_deployments(phase: str) -> None:
        for name, elf in (("desk", desk_elf), ("other-desk", desk_elf), ("client", client_elf)):
            if dump(programs[name]["id"], f"{phase}-{name}-onchain.so") != elf:
                raise RuntimeError(f"{name}: the deployed program does not equal the local ELF")
        checks.append(f"{phase} the run: the desk, its second deployment and the client equal their local ELFs")

    verify_deployments("before")

    def send(name: str, accounts: list[str], data: bytes, *, signers: list[Path] = (),
             refused: object = None) -> dict:
        nonlocal last_slot
        command = [str(args.hopper), "tx", "send", "--program", client,
                   "--keypair", str(args.payer), "--rpc", RPC, "--data", data.hex()]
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

    def returned(name: str, accounts: list[str], data: bytes, value: bytes, what: str) -> dict:
        """A call whose return data has to be `value`, set by the client."""
        tx = send(name, accounts, data)
        found = tx["meta"].get("returnData")
        if not value:
            if found is not None and base64.b64decode(found["data"][0]):
                raise RuntimeError(f"{name}: return data where none is declared")
        elif found is None or found["programId"] != client or base64.b64decode(found["data"][0]) != value:
            raise RuntimeError(f"{name}: return data {found}, expected {value.hex()} from the client")
        transactions[-1]["returnDataHex"] = value.hex()
        checks.append(f"{name}: {what}")
        return tx

    def refusal(name: str, accounts: list[str], data: bytes, error: object, what: str) -> None:
        send(name, accounts, data, refused=error)
        checks.append(f"{name}: {what}, refused with {json.dumps(error)}")

    # A book that holds lamports and one that does not exist.
    _, empty = keypair("empty-book")
    _, jar = keypair("jar")
    book = payer

    returned("price", [book, desk], bytes([0]) + u64(14), u64(42), "a u64 through a generated call: 3 x 14")
    returned("open-funded", [book, desk], bytes([1]), bytes([1]), "a bool: the book holds lamports")
    returned("open-empty", [empty, desk], bytes([1]), bytes([0]), "a bool: the book holds none")
    returned("keeper", [book, desk], bytes([2]), b58decode(book), "an address: the book's own")
    returned("terms", [book, desk], bytes([3]) + (6).to_bytes(4, "little"), u64(42),
             "a struct read into the client's own type: lot 6 at price 42")
    returned("touch", [book, desk], bytes([4]), b"", "a call that returns nothing")

    refusal("pinned-other-deployment", [book, other_desk], bytes([0]) + u64(14), err("IncorrectProgramId"),
            "`Program<'info, desk::Id>` given another deployment of the same code")
    returned("price-at", [book, other_desk], bytes([5]) + u64(14), u64(42),
             "`invoke_on` calls the address it is given")

    # The client opens its own ledger, then lends it: read-only to one call,
    # released to a call that takes it writable, and written afterwards.
    ledger_key, ledger = keypair("ledger")
    tx = send("open-ledger", ["payer:sw", f"{ledger}:sw", SYSTEM], bytes([13]), signers=[ledger_key])
    opened = account(ledger, tx["slot"])
    data = base64.b64decode(opened["data"][0])
    minimum = rpc("getMinimumBalanceForRentExemption", [LEDGER_LEN])
    if opened["owner"] != client or len(data) != LEDGER_LEN or data[0] != 7 or data[1] != 1:
        raise RuntimeError("open-ledger: not the client's ledger")
    if data[16:] != bytes(8) or opened["lamports"] != minimum:
        raise RuntimeError("open-ledger: not empty or not funded with exactly its rent")
    checks.append(f"open-ledger: {LEDGER_LEN} bytes owned by the client, discriminator 7, empty, rent exact")
    tx = returned("held", [f"{ledger}:w", desk], bytes([6]) + u64(10), u64(30 + minimum),
                  "a held account lent to two calls: the quote plus the lamports the desk weighed")
    after = account(ledger, tx["slot"])
    data = base64.b64decode(after["data"][0])
    if data[16:] != u64(30) or after["lamports"] != minimum:
        raise RuntimeError("held: the ledger does not carry the quote, or its balance moved")
    checks.append("held: the client wrote the quote into the ledger once it held it again")

    returned("tip-with-jar", [book, f"{jar}:w", desk], bytes([7, 1]), u64(1), "an optional role filled in")
    returned("tip-without-jar", [book, f"{jar}:w", desk], bytes([7, 0]), u64(0), "an optional role left out")

    refusal("drifted-touch", [book, desk], bytes([8]), err("InvalidAccountData"),
            "the interface says a value comes back and the desk sets none")
    refusal("drifted-relay", [book, desk, other_desk], bytes([9]), err("IncorrectProgramId"),
            "the value was set by a program the desk called")
    refusal("drifted-level", [book, desk], bytes([10]), err("AccountDataTooSmall"),
            "four bytes where eight are declared")
    refusal("drifted-flag", [book, desk], bytes([11]), err("InvalidAccountData"),
            "a byte that is not a bool")
    refusal("drifted-quote", [book, desk], bytes([12]) + u64(14), err("InvalidAccountData"),
            "eight bytes where four are declared")

    verify_deployments("after")
    if run(["git", "rev-parse", "HEAD"]).strip() != source or run(["git", "status", "--porcelain"]).strip():
        raise RuntimeError("source changed during capture")
    write("receipt.json", {
        "schema": "hopper.typed-calls-devnet.v1",
        "rpc": RPC,
        "genesisHash": GENESIS,
        "sourceCommit": source,
        "payer": payer,
        "programs": programs,
        "ledger": ledger,
        "transactions": transactions,
        "checks": checks,
    })
    print(f"{len(transactions)} transactions, {len(checks)} checks", flush=True)


if __name__ == "__main__":
    main()
