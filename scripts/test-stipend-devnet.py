#!/usr/bin/env python3
"""Run the stipend fixture on public devnet.

Deploys the stipend program fresh and runs both of its instructions
against the cluster's own SPL Token program. A stipend is an account
with no header that keeps its seeds and its bump, and signs a token
transfer out of a purse nobody holds a key for. The test VM runs the
same ELF against a bundled token program. This is the check on a
cluster: a creation signed with seeds, then transfers signed with the
bump the account stores, each with the accounts read back.

The run opens a stipend at the canonical bump and one at a lower bump,
draws from both, draws up to the limit, and records every refusal with
the accounts unchanged. The deployed program has to equal the local ELF
before and after.

Compute units are recorded with the token program's share taken from
the log. Pass the test VM's figures to have them recorded next to the
cluster's. The token program on a cluster is not the one in the test
VM, so only the stipend's own share is compared.

Build the ELF first:

    cargo-build-sbf --tools-version v1.57 --lto --arch v3 \\
        --manifest-path bench/framework-comparison/programs/stipend/hopper/Cargo.toml

Keypairs and output stay under ignored target/. Only the explicit public
devnet endpoint is used, through a client configuration this run writes.
This spends devnet SOL on one deployment, a mint, three token accounts
and fees.
"""
from __future__ import annotations

import argparse
import base64
import json
import re
import runpy
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
F = runpy.run_path(str(ROOT / "scripts/test-framework-fixtures-devnet.py"))
run, rpc, finalize = (F[k] for k in ("run", "rpc", "finalize"))
RPC, GENESIS, SYSTEM = (F[k] for k in ("RPC", "GENESIS", "SYSTEM"))
b58decode, b58encode, derive, sha256 = (F[k] for k in ("b58decode", "b58encode", "derive", "sha256"))

TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
SEED = b"stipend"
SEEDED_DISC = F["SEEDED_DISC"]
# Limit, drawn, payee and bump, after the header.
BODY = 8 + 8 + 32 + 1
TRANSFER_CHECKED = 12
DECIMALS = 6
LIMIT = 900
HELD = 5_000
FIRST = 400
# A refusal whose error the run records without naming it first.
ANY_ERROR = "any error"


def layout(size: int) -> dict[str, int]:
    """Where a stipend of this size keeps each field. With no header the
    account closes with a final tag after the bump."""
    if size == BODY + 1:
        return {"size": size, "header": 0, "tag": size - 1}
    if size == 9 + BODY:
        return {"size": size, "header": 9}
    raise ValueError(f"unexpected stipend size {size}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--payer", type=Path, required=True)
    parser.add_argument("--hopper", type=Path, required=True)
    parser.add_argument("--elf", type=Path, required=True, help="the compiled stipend program")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--vm-open", type=int, help="the test VM's compute units for open")
    parser.add_argument("--vm-draw", type=int, help="the test VM's compute units for draw")
    parser.add_argument("--vm-token", type=int,
                        help="the token program's share of the test VM's draw")
    args = parser.parse_args()
    out = args.out.resolve()
    if not out.is_relative_to(ROOT / "target"):
        raise RuntimeError("output must stay under ignored target/")
    if rpc("getGenesisHash", []) != GENESIS:
        raise RuntimeError("public endpoint did not return the devnet genesis")
    if run(["git", "status", "--porcelain"]).strip():
        raise RuntimeError("commit source before capturing live evidence")
    source = run(["git", "rev-parse", "HEAD"]).strip()

    elf = args.elf.read_bytes()
    out.mkdir(parents=True, exist_ok=False)
    keys = out / "keys"
    keys.mkdir()
    payer_path = args.payer.resolve()
    payer = run(["solana-keygen", "pubkey", str(payer_path)]).strip()
    transactions: list[dict] = []
    checks: list[str] = []
    last_slot = 0

    # The token client reads its endpoint and its signer from here, never
    # from the machine's own configuration.
    config = out / "client.yml"
    config.write_text(f"json_rpc_url: {RPC}\nwebsocket_url: ''\n"
                      f"keypair_path: {json.dumps(str(payer_path))}\ncommitment: finalized\n",
                      encoding="utf-8")

    def write(name: str, value: object) -> None:
        (out / name).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def keypair(name: str) -> tuple[Path, str]:
        path = keys / f"{name}.json"
        run(["solana-keygen", "new", "--no-bip39-passphrase", "--silent", "--outfile", str(path)])
        return path, run(["solana-keygen", "pubkey", str(path)]).strip()

    def account(address: str, slot: int) -> dict | None:
        return rpc("getMultipleAccounts", [[address], {"encoding": "base64", "commitment": "finalized",
                                                       "minContextSlot": slot}])["value"][0]

    def data_of(address: str, slot: int) -> bytes:
        return base64.b64decode(account(address, slot)["data"][0])

    def word(data: bytes, offset: int) -> int:
        return int.from_bytes(data[offset:offset + 8], "little")

    def tokens(address: str, slot: int) -> int:
        return word(data_of(address, slot), 64)

    def token(*argv: str) -> str:
        # The payer is named on every call: an account whose owner is a
        # stipend's address has no default signer to pay for it.
        return run(["spl-token", "-C", str(config), "--url", RPC, *argv, "--fee-payer", str(payer_path)])

    def settled(address: str, owner: str, wait: int = 90) -> dict:
        """A token account the client created, once the cluster finalized it."""
        for _ in range(wait):
            value = account(address, 0)
            if value is not None:
                data = base64.b64decode(value["data"][0])
                if value["owner"] != TOKEN or len(data) != 165 or data[32:64] != b58decode(owner):
                    raise RuntimeError(f"{address}: not a token account of {owner}")
                return value
            time.sleep(1)
        raise RuntimeError(f"{address}: the cluster did not finalize the account")

    def send(name: str, program: str, accounts: list[str], data: bytes, *, signers: list[Path] = (),
             refused: object = None) -> dict:
        nonlocal last_slot
        command = [str(args.hopper), "tx", "send", "--program", program,
                   "--keypair", str(payer_path), "--rpc", RPC, "--data", data.hex()]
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
        if record["error"] is None if refused is ANY_ERROR else record["error"] != refused:
            raise RuntimeError(f"{name}: expected {refused}, the cluster reported {record['error']}")
        outcome = "finalized" if refused is None else f"refused with {json.dumps(record['error'])}"
        print(f"{name}: {outcome}, {record['computeUnits']} CU", flush=True)
        return tx

    def inner_calls(tx: dict) -> list[dict]:
        return [ix for group in tx["meta"]["innerInstructions"] for ix in group["instructions"]]

    def one_call(name: str, tx: dict, program: str, accounts: list[str]) -> bytes:
        """The instruction made exactly one call, into this program, naming
        these accounts in this order. Returns the call's data."""
        keys_of = tx["transaction"]["message"]["accountKeys"]
        calls = inner_calls(tx)
        if len(calls) != 1:
            raise RuntimeError(f"{name}: {len(calls)} inner calls")
        [call] = calls
        named = [keys_of[i] for i in call["accounts"]]
        if keys_of[call["programIdIndex"]] != program or named != accounts:
            raise RuntimeError(f"{name}: the call is not the one expected")
        return b58decode(call["data"])

    def token_share(tx: dict) -> int:
        """What the token program spent inside the instruction, from the log."""
        spent = [int(m[1]) for line in tx["meta"]["logMessages"]
                 if (m := re.fullmatch(rf"Program {TOKEN} consumed (\d+) of \d+ compute units", line))]
        if len(spent) != 1:
            raise RuntimeError("expected one token program call in the log")
        return spent[0]

    # Deploy, and hold the cluster's copy to the local ELF.
    key_path, program_id = keypair("stipend")
    deploy = json.loads(run(["solana", "program", "deploy", str(args.elf), "--program-id", str(key_path),
                             "--url", RPC, "--keypair", str(payer_path), "--commitment", "finalized",
                             "--use-rpc", "--max-len", str(len(elf)), "--output", "json"]))
    write("deploy-stipend.json", deploy)
    print(f"deployed stipend: {program_id}", flush=True)

    def verify_deployment(phase: str) -> None:
        dump = out / f"{phase}-stipend-onchain.so"
        run(["solana", "program", "dump", program_id, str(dump), "--url", RPC,
             "--keypair", str(payer_path), "--commitment", "finalized"])
        if dump.read_bytes() != elf:
            raise RuntimeError("the deployed program does not equal the local ELF")
        checks.append(f"{phase} the run: the deployed program equals the local ELF")

    verify_deployment("before")

    payee_path, payee = keypair("payee")
    other_path, other = keypair("other")
    payee_bytes, program_bytes = b58decode(payee), b58decode(program_id)
    derived = [(bump, address) for bump in range(255, -1, -1)
               if (address := derive([SEED, payee_bytes], bump, program_bytes)) is not None]
    (bump, address), (low_bump, low_address) = derived[0], derived[1]
    stipend, low_stipend = b58encode(address), b58encode(low_address)

    # A mint, a purse for each stipend and the payee's own token account.
    mint_path, mint = keypair("mint")
    purse_path, purse = keypair("purse")
    low_purse_path, low_purse = keypair("purse-low")
    wallet_path, wallet = keypair("wallet")
    token("create-token", str(mint_path), "--decimals", str(DECIMALS))
    for path, owner in ((purse_path, stipend), (low_purse_path, low_stipend), (wallet_path, payee)):
        token("create-account", mint, str(path), "--owner", owner)
    unit = 10 ** DECIMALS
    for target in (purse, low_purse):
        token("mint", mint, f"{HELD // unit}.{HELD % unit:0{DECIMALS}d}", target)
    for target, owner in ((purse, stipend), (low_purse, low_stipend), (wallet, payee)):
        settled(target, owner)
    for _ in range(90):
        if tokens(purse, 0) == HELD and tokens(low_purse, 0) == HELD:
            break
        time.sleep(1)
    else:
        raise RuntimeError("the purses do not hold the minted amount")
    checks.append(f"token setup: a mint with {DECIMALS} decimals, two purses of {HELD} whose authority is "
                  "a stipend's address, and the payee's account")

    def open_data(limit: int, with_bump: int) -> bytes:
        return bytes([0]) + limit.to_bytes(8, "little") + bytes([with_bump])

    def draw_data(amount: int) -> bytes:
        return bytes([1]) + amount.to_bytes(8, "little") + bytes([DECIMALS])

    def draw_accounts(signer: str, target: str, from_purse: str, signs: bool = True) -> list[str]:
        return [f"{signer}:s" if signs else signer, f"{target}:w", f"{from_purse}:w", mint,
                f"{wallet}:w", TOKEN]

    def opened(name: str, target: str, with_bump: int, tx: dict) -> dict[str, int]:
        value = account(target, tx["slot"])
        if value is None or value["owner"] != program_id:
            raise RuntimeError(f"{name}: missing account or wrong owner")
        data = base64.b64decode(value["data"][0])
        at = layout(len(data))
        start = at["header"]
        if (word(data, start), word(data, start + 8)) != (LIMIT, 0):
            raise RuntimeError(f"{name}: wrong limit or amount drawn")
        if data[start + 16:start + 48] != payee_bytes or data[start + 48] != with_bump:
            raise RuntimeError(f"{name}: wrong stored payee or bump")
        if "tag" in at:
            if data[at["tag"]] & 0xC0 != 0x80:
                raise RuntimeError(f"{name}: the account does not close with a final tag")
        elif data[0] != SEEDED_DISC:
            raise RuntimeError(f"{name}: wrong seed tag")
        if value["lamports"] != rpc("getMinimumBalanceForRentExemption", [len(data)]):
            raise RuntimeError(f"{name}: the stipend does not hold the rent-exempt minimum")
        one_call(name, tx, SYSTEM, [target, payer])
        form = "no header, bump then final tag" if "tag" in at else "nine-byte header, bump last"
        checks.append(f"{name}: {len(data)} bytes ({form}), owned by the program, {value['lamports']} "
                      f"lamports, bump {with_bump} stored, created by a call signed with the stipend's seeds")
        return at

    def drew(name: str, target: str, from_purse: str, amount: int, tx: dict, before: bytes,
             purse_before: int, wallet_before: int, at: dict[str, int]) -> int:
        wire = one_call(name, tx, TOKEN, [from_purse, mint, wallet, target])
        if wire != bytes([TRANSFER_CHECKED]) + amount.to_bytes(8, "little") + bytes([DECIMALS]):
            raise RuntimeError(f"{name}: the token call is not the transfer expected")
        after = data_of(target, tx["slot"])
        drawn_at = at["header"] + 8
        expected = bytearray(before)
        expected[drawn_at:drawn_at + 8] = (word(before, drawn_at) + amount).to_bytes(8, "little")
        if after != bytes(expected):
            raise RuntimeError(f"{name}: more than the amount drawn changed in the stipend")
        if tokens(from_purse, tx["slot"]) != purse_before - amount \
                or tokens(wallet, tx["slot"]) != wallet_before + amount:
            raise RuntimeError(f"{name}: the tokens did not move as drawn")
        share = token_share(tx)
        transactions[-1]["tokenProgramComputeUnits"] = share
        checks.append(f"{name}: {amount} tokens from the purse to the payee by a transfer the stipend's "
                      f"address signed, {word(after, drawn_at)} drawn of {LIMIT}")
        return share

    def refusal(name: str, accounts: list[str], data: bytes, error: object, signers: list[Path],
                watched: list[str]) -> None:
        before = [account(address, last_slot) for address in watched]
        tx = send(name, program_id, accounts, data, signers=signers, refused=error)
        if [account(address, tx["slot"]) for address in watched] != before:
            raise RuntimeError(f"{name}: a refused instruction changed an account")
        checks.append(f"{name}: refused with {json.dumps(error)}, stipend, purse and wallet unchanged")

    def error(kind: str) -> dict:
        return {"InstructionError": [0, kind]}

    # Open at the canonical bump and draw.
    tx = send("open", program_id, ["payer:sw", payee, f"{stipend}:w", SYSTEM], open_data(LIMIT, bump))
    at = opened("open", stipend, bump, tx)
    open_units = tx["meta"]["computeUnitsConsumed"]

    before = data_of(stipend, tx["slot"])
    tx = send("draw", program_id, draw_accounts(payee, stipend, purse), draw_data(FIRST),
              signers=[payee_path])
    share = drew("draw", stipend, purse, FIRST, tx, before, HELD, 0, at)
    draw_units = tx["meta"]["computeUnitsConsumed"]

    watched = [stipend, purse, wallet]
    refusal("draw-nothing", draw_accounts(payee, stipend, purse), draw_data(0),
            error("InvalidArgument"), [payee_path], watched)
    refusal("draw-over-the-limit", draw_accounts(payee, stipend, purse), draw_data(LIMIT - FIRST + 1),
            error("InsufficientFunds"), [payee_path], watched)
    refusal("draw-another-signer", draw_accounts(other, stipend, purse), draw_data(1),
            error("InvalidSeeds"), [other_path], watched)
    refusal("draw-unsigned", draw_accounts(payee, stipend, purse, signs=False), draw_data(1),
            error("MissingRequiredSignature"), [], watched)

    # A purse the stipend is not the authority of stays where it is.
    before = data_of(stipend, last_slot)
    low_held = tokens(low_purse, last_slot)
    tx = send("draw-foreign-purse", program_id, draw_accounts(payee, stipend, low_purse), draw_data(1),
              signers=[payee_path], refused={"InstructionError": [0, {"Custom": 4}]})
    if data_of(stipend, tx["slot"]) != before or tokens(low_purse, tx["slot"]) != low_held:
        raise RuntimeError("draw-foreign-purse: a refused draw changed the stipend or the purse")
    checks.append("draw-foreign-purse: the token program refused a purse of another authority, "
                  "nothing changed")

    # Up to the limit and no further.
    tx = send("draw-the-rest", program_id, draw_accounts(payee, stipend, purse),
              draw_data(LIMIT - FIRST), signers=[payee_path])
    drew("draw-the-rest", stipend, purse, LIMIT - FIRST, tx, before, HELD - FIRST, FIRST, at)
    refusal("draw-when-spent", draw_accounts(payee, stipend, purse), draw_data(1),
            error("InsufficientFunds"), [payee_path], watched)

    # The same payee at a lower bump: the account signs with the bump it
    # was created at.
    tx = send("open-low-bump", program_id, ["payer:sw", payee, f"{low_stipend}:w", SYSTEM],
              open_data(LIMIT, low_bump))
    low_at = opened("open-low-bump", low_stipend, low_bump, tx)
    before = data_of(low_stipend, tx["slot"])
    tx = send("draw-low-bump", program_id, draw_accounts(payee, low_stipend, low_purse), draw_data(FIRST),
              signers=[payee_path])
    drew("draw-low-bump", low_stipend, low_purse, FIRST, tx, before, HELD, LIMIT, low_at)

    # The right bump does not create at an address it does not derive.
    _, stray = keypair("stray")
    tx = send("open-wrong-address", program_id, ["payer:sw", payee, f"{stray}:w", SYSTEM],
              open_data(LIMIT, bump), refused=ANY_ERROR)
    if account(stray, tx["slot"]) is not None:
        raise RuntimeError("open-wrong-address: a refused creation made an account")
    checks.append(f"open-wrong-address: refused with {json.dumps(tx['meta']['err'])}, nothing created")

    verify_deployment("after")

    compute = {"open": open_units, "draw": draw_units, "drawTokenProgram": share,
               "drawWithoutTokenProgram": draw_units - share}
    if args.vm_open is not None:
        compute["testVmOpen"] = args.vm_open
    if args.vm_draw is not None and args.vm_token is not None:
        compute["testVmDraw"] = args.vm_draw
        compute["testVmDrawTokenProgram"] = args.vm_token
        compute["testVmDrawWithoutTokenProgram"] = args.vm_draw - args.vm_token
    write("receipt.json", {
        "genesis": GENESIS, "rpc": RPC, "source": source, "payer": payer,
        "program": {"id": program_id, "bytes": len(elf), "elfSha256": sha256(elf),
                    "deploySignature": deploy.get("signature")},
        "stipends": {"canonical": {"address": stipend, "bump": bump},
                     "lower": {"address": low_stipend, "bump": low_bump}},
        "accountBytes": at["size"], "computeUnits": compute,
        "transactions": transactions, "checks": checks, "finalSlot": last_slot,
    })
    print(json.dumps(compute), flush=True)
    print(f"{len(transactions)} transactions, {len(checks)} checks", flush=True)


if __name__ == "__main__":
    main()
