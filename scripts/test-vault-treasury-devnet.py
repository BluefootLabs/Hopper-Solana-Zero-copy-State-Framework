#!/usr/bin/env python3
"""Run the comparison vault and treasury on public devnet.

Deploys the two Hopper programs `scripts/bench-framework-comparison.py`
measures as sBPF v3, fresh, and runs the instructions of each that call
the System program: the vault's four, and the treasury's creation and its
deposit. Each local ELF has to be the one the given run recorded, and each
deployed program has to equal it before and after.

A call's account record carries five fields and an unsigned call leaves
its seed pointer unset. Both ran on Agave's loader code in the test VM.
This is the same check on a cluster: a creation signed with seeds, and a
transfer that signs for nothing, each with the accounts read back.

Compute units are recorded next to the test VM's figure for the same ELF.
Deposit, withdraw and close have to match it. Creation is recorded with
its difference: it reads the cluster's Rent sysvar and depends on the
payer's bump.

Build the ELFs first with `scripts/bench-framework-comparison.py` (they
land in `bench/framework-comparison/results/grid`). Keypairs and output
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
RPC, GENESIS, SYSTEM = (F[k] for k in ("RPC", "GENESIS", "SYSTEM"))
b58decode, b58encode, derive, sha256 = (F[k] for k in ("b58decode", "b58encode", "derive", "sha256"))

# Fixed fields, stored authority and one closing byte after the header:
# the bump, or the final tag of a layout with no header.
BODY_SIZE = {"vault": 16 + 32 + 1, "treasury": 3 + 32 + 16 + 32 + 1}


def header_size(case: str, space: int) -> int:
    header = space - BODY_SIZE[case]
    if header not in F["HEADER_LENGTHS"]:
        raise ValueError(f"{case}: unsupported header length {header}")
    return header


def check_created(case: str, created: dict | None, owner: str, space: int, payer: bytes, bump: int,
                  header: int) -> None:
    if created is None or created["owner"] != owner:
        raise RuntimeError(f"{case}: missing account or wrong owner")
    data = base64.b64decode(created["data"][0])
    if len(data) != space:
        raise RuntimeError(f"{case}: wrong size")
    if data[-33:-1] != payer:
        raise RuntimeError(f"{case}: wrong stored authority")
    if header == 0:
        # No header and no kept bump: the account closes with the final
        # tag, the high bit and six bits of the layout's fingerprint.
        if data[-1] & 0xC0 != 0x80:
            raise RuntimeError(f"{case}: the account does not close with a final tag")
    elif data[0] != F["SEEDED_DISC"] or data[-1] != bump:
        raise RuntimeError(f"{case}: wrong seed tag or bump")



# System instructions. Creation is the one that accepts an address that
# already holds lamports: the new account first, then the payer.
CREATE = 13
TRANSFER = 2
AMOUNT = 500_000
GIFT = 1_000_000


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--payer", type=Path, required=True)
    parser.add_argument("--hopper", type=Path, required=True)
    parser.add_argument("--grid", type=Path, default=ROOT / "bench/framework-comparison/results/grid")
    parser.add_argument("--flows", type=Path, required=True,
                        help="the flows.json of the run that measured the two ELFs")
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

    flows = json.loads(args.flows.read_text(encoding="utf-8"))
    measured: dict[str, dict] = {}
    elfs: dict[str, Path] = {}
    spaces = {}
    headers = {}
    for case in ("vault", "treasury"):
        [row] = [row for row in flows if row["case"] == case and row["framework"] == "hopper"]
        path = args.grid / case / "hopper" / f"{case}_hopper.so"
        if sha256(path.read_bytes()) != row["sha256"]:
            raise RuntimeError(f"{case}: the local ELF is not the one the run measured; rebuild first")
        measured[case] = {step["name"]: step["compute_units"] for step in row["instructions"]}
        spaces[case] = row["layouts"][case]["bytes"]
        headers[case] = header_size(case, spaces[case])
        elfs[case] = path

    out.mkdir(parents=True, exist_ok=False)
    keys = out / "keys"
    keys.mkdir()
    payer = run(["solana-keygen", "pubkey", str(args.payer)]).strip()
    payer_bytes = b58decode(payer)
    transactions: list[dict] = []
    checks: list[str] = []
    mismatches: list[str] = []
    last_slot = 0

    def write(name: str, value: object) -> None:
        (out / name).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def keypair(name: str) -> tuple[Path, str]:
        path = keys / f"{name}.json"
        run(["solana-keygen", "new", "--no-bip39-passphrase", "--silent", "--outfile", str(path)])
        return path, run(["solana-keygen", "pubkey", str(path)]).strip()

    def account(address: str, slot: int) -> dict | None:
        return rpc("getMultipleAccounts", [[address], {"encoding": "base64", "commitment": "finalized",
                                                       "minContextSlot": slot}])["value"][0]

    def send(name: str, program: str, accounts: list[str], data: bytes, refused: object = None) -> dict:
        nonlocal last_slot
        command = [str(args.hopper), "tx", "send", "--program", program,
                   "--keypair", str(args.payer), "--rpc", RPC, "--data", data.hex()]
        for spec in accounts:
            command += ["--account", spec]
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

    def compare(case: str, step: str, tx: dict, exact: bool) -> None:
        units, local = tx["meta"]["computeUnitsConsumed"], measured[case][step]
        transactions[-1]["testVmComputeUnits"] = local
        if units == local:
            checks.append(f"{case} {step}: {units} CU, the test VM's figure")
        elif exact:
            mismatches.append(f"{case} {step}: {units} CU on devnet, {local} in the test VM")
        else:
            checks.append(f"{case} {step}: {units} CU on devnet, {local} in the test VM "
                          "(creation reads the cluster's rent and bump)")

    def inner_calls(tx: dict) -> list[dict]:
        return [ix for group in tx["meta"]["innerInstructions"] for ix in group["instructions"]]

    def one_system_call(name: str, tx: dict, accounts: list[str], tag: int) -> bytes:
        """The instruction made exactly one call, into the System program,
        naming these accounts in this order. Returns the call's data."""
        keys_of = tx["transaction"]["message"]["accountKeys"]
        calls = inner_calls(tx)
        if len(calls) != 1:
            raise RuntimeError(f"{name}: {len(calls)} inner calls")
        [call] = calls
        named = [keys_of[i] for i in call["accounts"]]
        wire = b58decode(call["data"])
        if keys_of[call["programIdIndex"]] != SYSTEM or named != accounts or wire[:4] != tag.to_bytes(4, "little"):
            raise RuntimeError(f"{name}: the call is not the System instruction expected")
        checks.append(f"{name}: one call into the System program, instruction {tag}, {len(named)} accounts")
        return wire

    def created_as(name: str, wire: bytes, space: int, owner: str) -> int:
        """The creation call asked for this space under this owner.
        Returns the lamports it asked for."""
        asked = int.from_bytes(wire[12:20], "little")
        if len(wire) != 52 or asked != space or wire[20:52] != b58decode(owner):
            raise RuntimeError(f"{name}: the creation call does not ask for {space} bytes under the program")
        return int.from_bytes(wire[4:12], "little")

    programs: dict[str, dict] = {}
    for case, path in elfs.items():
        elf = path.read_bytes()
        key_path, program_id = keypair(case)
        deploy = json.loads(run(["solana", "program", "deploy", str(path), "--program-id", str(key_path),
                                 "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized",
                                 "--use-rpc", "--max-len", str(len(elf)), "--output", "json"]))
        write(f"deploy-{case}.json", deploy)
        programs[case] = {"id": program_id, "bytes": len(elf), "elfSha256": sha256(elf),
                          "deploySignature": deploy.get("signature")}
        print(f"deployed {case}: {program_id}", flush=True)

    def verify_deployments(phase: str) -> None:
        for case, path in elfs.items():
            dump = out / f"{phase}-{case}-onchain.so"
            run(["solana", "program", "dump", programs[case]["id"], str(dump), "--url", RPC,
                 "--keypair", str(args.payer), "--commitment", "finalized"])
            if dump.read_bytes() != path.read_bytes():
                raise RuntimeError(f"{case}: the deployed program does not equal the local ELF")
        checks.append(f"{phase} the run: both deployed programs equal the ELFs the run measured")

    verify_deployments("before")

    def pda(seed: bytes, program_id: str) -> tuple[str, int]:
        program_bytes = b58decode(program_id)
        for bump in range(255, 0, -1):
            address = derive([seed, payer_bytes], bump, program_bytes)
            if address is not None:
                return b58encode(address), bump
        raise RuntimeError("no bump derives an address")

    def lamports(address: str, slot: int) -> int:
        value = account(address, slot)
        return 0 if value is None else value["lamports"]

    def word(address: str, slot: int, offset: int) -> int:
        data = base64.b64decode(account(address, slot)["data"][0])
        return int.from_bytes(data[offset:offset + 8], "little")

    vault_space = spaces["vault"]
    vault_header = headers["vault"]
    program_id = programs["vault"]["id"]
    vault, bump = pda(b"vault", program_id)
    programs["vault"].update({"vault": vault, "bump": bump})
    tx = send("vault-initialize", program_id, ["payer:sw", f"{vault}:w", SYSTEM], bytes([0, bump]))
    compare("vault", "initialize", tx, exact=False)
    wire = one_system_call("vault-initialize", tx, [vault, payer], CREATE)
    funded = created_as("vault-initialize", wire, vault_space, program_id)
    created = account(vault, tx["slot"])
    check_created("vault", created, program_id, vault_space, payer_bytes, bump, vault_header)
    rent = created["lamports"]
    if rent != rpc("getMinimumBalanceForRentExemption", [vault_space]) or funded != rent:
        raise RuntimeError("vault-initialize: the vault does not hold the rent-exempt minimum")
    checks.append(f"vault-initialize: {vault_space} bytes, owned by the program, {rent} lamports, created by a call "
                  "signed with the vault's seeds")

    tx = send("vault-deposit", program_id, ["payer:sw", f"{vault}:w", SYSTEM],
              bytes([1]) + AMOUNT.to_bytes(8, "little"))
    compare("vault", "deposit", tx, exact=True)
    one_system_call("vault-deposit", tx, [payer, vault], TRANSFER)
    if lamports(vault, tx["slot"]) != rent + AMOUNT or word(vault, tx["slot"], vault_header) != AMOUNT \
            or word(vault, tx["slot"], vault_header + 8) != 1:
        raise RuntimeError("vault-deposit: the lamports, the balance or the deposit count is wrong")
    checks.append(f"vault-deposit: {AMOUNT} lamports moved by a call that signs for nothing, balance "
                  f"{AMOUNT}, one deposit")

    before = account(vault, last_slot)
    tx = send("vault-deposit-nothing", program_id, ["payer:sw", f"{vault}:w", SYSTEM],
              bytes([1]) + (0).to_bytes(8, "little"), refused={"InstructionError": [0, "InvalidArgument"]})
    if account(vault, tx["slot"]) != before or inner_calls(tx):
        raise RuntimeError("vault-deposit-nothing: a refused deposit changed the vault or made a call")
    checks.append("vault-deposit-nothing: refused with InvalidArgument, no call made, vault unchanged")

    tx = send("vault-withdraw", program_id, ["payer:sw", f"{vault}:w"],
              bytes([2]) + AMOUNT.to_bytes(8, "little"))
    compare("vault", "withdraw", tx, exact=True)
    if lamports(vault, tx["slot"]) != rent or word(vault, tx["slot"], vault_header) != 0:
        raise RuntimeError("vault-withdraw: the lamports or the balance is wrong")
    checks.append(f"vault-withdraw: {AMOUNT} lamports back, balance 0")

    tx = send("vault-close", program_id, ["payer:sw", f"{vault}:w"], bytes([3]))
    compare("vault", "close", tx, exact=True)
    closed = account(vault, tx["slot"])
    if closed is not None and (closed["lamports"] != 0 or closed["owner"] != SYSTEM):
        raise RuntimeError("vault-close: the vault is still there")
    checks.append("vault-close: the vault is gone")

    # The treasury: creation and one deposit. `total_deposited` is the last
    # field: three bytes, the guardian and the proposal count come first.
    program_id = programs["treasury"]["id"]
    treasury, bump = pda(b"treasury", program_id)
    programs["treasury"].update({"treasury": treasury, "bump": bump})
    _, guardian = keypair("guardian")
    tx = send("treasury-init", program_id, ["payer:sw", f"{treasury}:w", SYSTEM],
              bytes([0, 1]) + b58decode(guardian) + bytes([bump]))
    compare("treasury", "init_treasury", tx, exact=False)
    wire = one_system_call("treasury-init", tx, [treasury, payer], CREATE)
    treasury_space = spaces["treasury"]
    funded = created_as("treasury-init", wire, treasury_space, program_id)
    created = account(treasury, tx["slot"])
    check_created("treasury", created, program_id, treasury_space, payer_bytes, bump, headers["treasury"])
    rent = created["lamports"]
    if rent != rpc("getMinimumBalanceForRentExemption", [treasury_space]) or funded != rent:
        raise RuntimeError("treasury-init: the treasury does not hold the rent-exempt minimum")
    total = headers["treasury"] + 3 + 32 + 8
    checks.append(f"treasury-init: {len(base64.b64decode(created['data'][0]))} bytes, owned by the "
                  f"program, {rent} lamports")

    tx = send("treasury-deposit", program_id, ["payer:sw", f"{treasury}:w", SYSTEM],
              bytes([3]) + GIFT.to_bytes(8, "little"))
    compare("treasury", "deposit", tx, exact=True)
    one_system_call("treasury-deposit", tx, [payer, treasury], TRANSFER)
    if lamports(treasury, tx["slot"]) != rent + GIFT or word(treasury, tx["slot"], total) != GIFT:
        raise RuntimeError("treasury-deposit: the lamports or the recorded total is wrong")
    checks.append(f"treasury-deposit: {GIFT} lamports moved by a call that signs for nothing, total {GIFT}")

    verify_deployments("after")
    write("receipt.json", {
        "genesis": GENESIS, "rpc": RPC, "source": source, "payer": payer, "programs": programs,
        "transactions": transactions, "checks": checks, "computeUnitMismatches": mismatches,
        "finalSlot": last_slot,
    })
    print(f"{len(transactions)} transactions, {len(checks)} checks", flush=True)
    if mismatches:
        raise RuntimeError("; ".join(mismatches))


if __name__ == "__main__":
    main()
