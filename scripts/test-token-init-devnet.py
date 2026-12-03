#!/usr/bin/env python3
"""Run the token-creation fixture on public devnet.

Deploys `bench/token-init/program` as a fresh program and has its generated
`init` and `init_if_needed` code create token accounts, mints and associated
token accounts against the SPL Token, Token-2022 and Associated Token
Account programs the cluster runs. Every account it creates is read back
and compared field by field with what creation should leave, and every
refusal the compiled tests make that a cluster can stage is made again: the
transaction is landed, its error compared, and the watched account compared
before and after.

Where the compiled tests edit an account's bytes, this run changes the
account the way a holder can: a delegate is approved, a close authority is
set, an account is handed to another owner, a mint authority is moved.

Build the ELF first:
  cargo build-sbf --arch v3 --manifest-path bench/token-init/program/Cargo.toml \
    --sbf-out-dir target/token-init -- --locked
Keypairs and output stay under ignored target/. Only the explicit public
devnet endpoint is used. This spends devnet SOL on the deployment, on the
accounts it creates and on fees.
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
b58decode, b58encode, derive, sha256 = (F[k] for k in ("b58decode", "b58encode", "derive", "sha256"))
RPC, GENESIS, SYSTEM = (F[k] for k in ("RPC", "GENESIS", "SYSTEM"))

TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
TOKEN_2022 = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb"
ASSOCIATED = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"

# Token-2022 extension type numbers.
MINT_CLOSE_AUTHORITY, IMMUTABLE_OWNER, NON_TRANSFERABLE, PERMANENT_DELEGATE, NON_TRANSFERABLE_ACCOUNT = 3, 7, 9, 12, 13
ACCOUNT_LEN, MINT_LEN = 165, 82


def err(name: str) -> dict:
    return {"InstructionError": [0, name]}


def find(seeds: list[bytes], program: str) -> tuple[str, int]:
    """The canonical address and bump `seeds` derive under `program`."""
    program_bytes = b58decode(program)
    for bump in range(255, -1, -1):
        address = derive(seeds, bump, program_bytes)
        if address is not None:
            return b58encode(address), bump
    raise RuntimeError("no bump derives an address")


def associated(wallet: str, mint: str, token_program: str) -> str:
    return find([b58decode(wallet), b58decode(token_program), b58decode(mint)], ASSOCIATED)[0]


def extensions(data: bytes, base: int) -> list[int]:
    """Extension type numbers of a Token-2022 mint or account. Both put the
    account-type byte at offset 165 and the entries after it."""
    if len(data) <= base:
        return []
    found, at = [], ACCOUNT_LEN + 1
    while at + 4 <= len(data):
        kind = int.from_bytes(data[at:at + 2], "little")
        size = int.from_bytes(data[at + 2:at + 4], "little")
        if kind == 0:
            break
        found.append(kind)
        at += 4 + size
    return sorted(found)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--payer", type=Path, required=True)
    parser.add_argument("--hopper", type=Path, required=True)
    parser.add_argument("--elf", type=Path, required=True)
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
    elf = args.elf.read_bytes()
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

    def rent(size: int) -> int:
        return rpc("getMinimumBalanceForRentExemption", [size])

    def send(name: str, program: str, accounts: list[str], data: bytes, *, signers: list[Path] = (),
             refused: object = None) -> dict:
        nonlocal last_slot
        command = [str(args.hopper), "tx", "send", "--program", program,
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

    def refusal(name: str, accounts: list[str], data: bytes, watched: str, error: object,
                signers: list[Path] = ()) -> None:
        before = account(watched)
        tx = send(name, program, accounts, data, signers=signers, refused=error)
        if account(watched, tx["slot"]) != before:
            raise RuntimeError(f"{name}: a refused instruction changed {watched}")
        checks.append(f"{name}: refused with {json.dumps(error)}, account unchanged")

    def kept(name: str, accounts: list[str], data: bytes, watched: str) -> None:
        """`init_if_needed` over an account that is there: accepted, the
        account left byte for byte as it was, and nothing paid but the fee."""
        before = account(watched)
        tx = send(name, program, accounts, data)
        if account(watched, tx["slot"]) != before:
            raise RuntimeError(f"{name}: an existing account was rewritten")
        spent = tx["meta"]["preBalances"][0] - tx["meta"]["postBalances"][0]
        if spent != tx["meta"]["fee"]:
            raise RuntimeError(f"{name}: the payer paid {spent}, the fee is {tx['meta']['fee']}")
        checks.append(f"{name}: existing account accepted unchanged, the payer paid only the fee")

    def token_account(address: str, slot: int, owner_program: str, mint: str, holder: str, step: str,
                      wants: list[int] | None = None, size: int | None = None) -> None:
        """What creation leaves: owned by the token program, funded with the
        rent for its size and no more, empty, no authority but its holder."""
        value = account(address, slot)
        if value is None or value["owner"] != owner_program:
            raise RuntimeError(f"{step}: missing or not owned by {owner_program}")
        data = base64.b64decode(value["data"][0])
        if size is not None and len(data) != size:
            raise RuntimeError(f"{step}: {len(data)} bytes, expected {size}")
        if value["lamports"] != rent(len(data)):
            raise RuntimeError(f"{step}: holds {value['lamports']} lamports, rent is {rent(len(data))}")
        if data[:32] != b58decode(mint) or data[32:64] != b58decode(holder):
            raise RuntimeError(f"{step}: wrong mint or holder")
        if int.from_bytes(data[64:72], "little") != 0 or data[108] != 1:
            raise RuntimeError(f"{step}: not an empty initialized account")
        if data[72:76] != bytes(4) or data[109:113] != bytes(4) or data[129:133] != bytes(4):
            raise RuntimeError(f"{step}: carries a delegate, a native reserve or a close authority")
        found = extensions(data, ACCOUNT_LEN)
        if wants is not None and found != sorted(wants):
            raise RuntimeError(f"{step}: extensions {found}, expected {sorted(wants)}")
        checks.append(f"{step}: {len(data)} bytes under {owner_program[:8]}, mint and holder as declared, "
                      f"empty, no delegate or close authority, extensions {found}, rent exact")

    def mint_account(address: str, slot: int, owner_program: str, decimals: int, authority: str,
                     freeze: str | None, step: str, wants: list[int] | None = None) -> None:
        value = account(address, slot)
        if value is None or value["owner"] != owner_program:
            raise RuntimeError(f"{step}: missing or not owned by {owner_program}")
        data = base64.b64decode(value["data"][0])
        if value["lamports"] != rent(len(data)):
            raise RuntimeError(f"{step}: holds {value['lamports']} lamports, rent is {rent(len(data))}")
        if data[0:4] != (1).to_bytes(4, "little") or data[4:36] != b58decode(authority):
            raise RuntimeError(f"{step}: wrong mint authority")
        if int.from_bytes(data[36:44], "little") != 0 or data[44] != decimals or data[45] != 1:
            raise RuntimeError(f"{step}: wrong supply, decimals or state")
        if freeze is None:
            if data[46:50] != bytes(4):
                raise RuntimeError(f"{step}: has a freeze authority nobody declared")
        elif data[46:50] != (1).to_bytes(4, "little") or data[50:82] != b58decode(freeze):
            raise RuntimeError(f"{step}: wrong freeze authority")
        found = extensions(data, MINT_LEN)
        if wants is not None and found != sorted(wants):
            raise RuntimeError(f"{step}: extensions {found}, expected {sorted(wants)}")
        checks.append(f"{step}: {len(data)}-byte mint under {owner_program[:8]}, {decimals} decimals, "
                      f"authorities as declared, supply 0, extensions {found}, rent exact")

    # Deploy the fixture fresh and check the bytes on chain.
    program_key, program = keypair("program")
    deploy = json.loads(run(["solana", "program", "deploy", str(args.elf), "--program-id", str(program_key),
                             "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized",
                             "--output", "json"]))
    write("deploy.json", deploy)
    print(f"deployed: {program}", flush=True)

    def verify_deployment(phase: str) -> None:
        dump = out / f"{phase}-onchain.so"
        run(["solana", "program", "dump", program, str(dump), "--url", RPC,
             "--keypair", str(args.payer), "--commitment", "finalized"])
        if dump.read_bytes() != elf:
            raise RuntimeError("the deployed program does not equal the local ELF")
        checks.append(f"{phase} the run: the deployed program equals the local ELF byte for byte")

    verify_deployment("before")

    holder_key, holder = keypair("holder")
    wallet_key, wallet = keypair("wallet")
    authority_key, authority = keypair("authority")
    _, stranger = keypair("stranger")
    _, other = keypair("other")

    # --- Mints -----------------------------------------------------------
    # An SPL Token mint at a signing address takes its decimals from the
    # instruction.
    mints: dict[int, str] = {}
    for decimals in (0, 6, 9):
        mint_key, mint = keypair(f"mint-{decimals}")
        tx = send(f"mint-{decimals}", program, ["payer:sw", authority, f"{mint}:sw", TOKEN, SYSTEM],
                  bytes([7, decimals]), signers=[mint_key])
        mint_account(mint, tx["slot"], TOKEN, decimals, authority, authority, f"mint with {decimals} decimals")
        mints[decimals] = mint
    mint = mints[6]
    unsigned_key, unsigned = keypair("mint-unsigned")
    refusal("mint-unsigned", ["payer:sw", authority, f"{unsigned}:w", TOKEN, SYSTEM], bytes([7, 6]), unsigned,
            err("MissingRequiredSignature"))

    # A Token-2022 mint without extensions, made with the System program and
    # Token-2022 themselves, for the cases that need one.
    plain_key, plain = keypair("mint-token-2022")
    create = ((0).to_bytes(4, "little") + rent(MINT_LEN).to_bytes(8, "little")
              + MINT_LEN.to_bytes(8, "little") + b58decode(TOKEN_2022))
    send("token-2022-mint-allocate", SYSTEM, ["payer:sw", f"{plain}:sw"], create, signers=[plain_key])
    tx = send("token-2022-mint-initialize", TOKEN_2022, [f"{plain}:w"],
              bytes([20, 6]) + b58decode(authority) + bytes([0]))
    mint_account(plain, tx["slot"], TOKEN_2022, 6, authority, None, "plain Token-2022 mint", wants=[])

    # A Token-2022 mint with three extensions at an address derived from
    # its authority, created and then recognised.
    extended, _ = find([b"mint", b58decode(authority)], program)
    extended_accounts = ["payer:sw", authority, f"{extended}:w", TOKEN_2022, SYSTEM]
    tx = send("extended-mint-create", program, extended_accounts, bytes([8]))
    mint_account(extended, tx["slot"], TOKEN_2022, 6, authority, None, "derived Token-2022 mint",
                 wants=[NON_TRANSFERABLE, MINT_CLOSE_AUTHORITY, PERMANENT_DELEGATE])
    kept("extended-mint-again", extended_accounts, bytes([8]), extended)

    # --- A token account at a signing address ------------------------------
    def vault_accounts(vault: str, signs: bool, *, of_mint: str = mint, of_holder: str = holder,
                       token_program: str = TOKEN) -> list[str]:
        return ["payer:sw", of_mint, of_holder, f"{vault}:{'sw' if signs else 'w'}", token_program, SYSTEM]

    vault_key, vault = keypair("vault")
    tx = send("vault-create", program, vault_accounts(vault, True), bytes([0]), signers=[vault_key])
    token_account(vault, tx["slot"], TOKEN, mint, holder, "token account at a signing address", size=ACCOUNT_LEN)

    # Lamports already at the address stay there, and the payer covers the rest.
    prefunded_key, prefunded = keypair("vault-prefunded")
    prefund = rent(0)
    run(["solana", "transfer", prefunded, f"{prefund / 1e9:.9f}", "--allow-unfunded-recipient",
         "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized"])
    tx = send("vault-create-prefunded", program, vault_accounts(prefunded, True), bytes([0]),
              signers=[prefunded_key])
    token_account(prefunded, tx["slot"], TOKEN, mint, holder, "token account at a prefunded address",
                  size=ACCOUNT_LEN)
    paid = tx["meta"]["preBalances"][0] - tx["meta"]["postBalances"][0] - tx["meta"]["fee"]
    if paid != rent(ACCOUNT_LEN) - prefund:
        raise RuntimeError(f"vault-create-prefunded: the payer added {paid}, the shortfall is "
                           f"{rent(ACCOUNT_LEN) - prefund}")
    checks.append(f"vault-create-prefunded: {prefund} lamports were there, the payer added the missing {paid}")

    fresh_key, fresh = keypair("vault-refused")
    refusal("vault-unsigned", vault_accounts(fresh, False), bytes([0]), fresh, err("MissingRequiredSignature"))
    refusal("vault-mint-of-other-program", vault_accounts(fresh, True, of_mint=plain), bytes([0]), fresh,
            err("IncorrectProgramId"), signers=[fresh_key])
    refusal("vault-exists", vault_accounts(vault, True), bytes([0]), vault, err("AccountAlreadyInitialized"),
            signers=[vault_key])
    refusal("vault-program-slot", vault_accounts(fresh, True, token_program=TOKEN_2022), bytes([0]), fresh,
            err("IncorrectProgramId"), signers=[fresh_key])

    # --- The same account, accepted when it exists -------------------------
    ensured_key, ensured = keypair("vault-ensured")
    tx = send("ensure-vault-create", program, vault_accounts(ensured, True), bytes([1]), signers=[ensured_key])
    token_account(ensured, tx["slot"], TOKEN, mint, holder, "ensured token account", size=ACCOUNT_LEN)
    kept("ensure-vault-existing", vault_accounts(ensured, False), bytes([1]), ensured)
    refusal("ensure-vault-other-mint", vault_accounts(ensured, False, of_mint=mints[9]), bytes([1]), ensured,
            err("InvalidAccountData"))
    refusal("ensure-vault-other-holder", vault_accounts(ensured, False, of_holder=stranger), bytes([1]), ensured,
            err("IncorrectAuthority"))
    refusal("ensure-vault-not-a-token-account", vault_accounts(mints[0], False), bytes([1]), mints[0],
            err("AccountDataTooSmall"))
    # The holder approves a delegate: the account is no longer untouched.
    send("ensure-vault-approve", TOKEN, [f"{ensured}:w", other, f"{holder}:s"],
         bytes([4]) + (2**64 - 1).to_bytes(8, "little"), signers=[holder_key])
    refusal("ensure-vault-delegate", vault_accounts(ensured, False), bytes([1]), ensured, err("IncorrectAuthority"))
    send("ensure-vault-revoke", TOKEN, [f"{ensured}:w", f"{holder}:s"], bytes([5]), signers=[holder_key])
    kept("ensure-vault-revoked", vault_accounts(ensured, False), bytes([1]), ensured)
    # And sets a close authority, which stays.
    send("ensure-vault-set-close-authority", TOKEN, [f"{ensured}:w", f"{holder}:s"],
         bytes([6, 3, 1]) + b58decode(other), signers=[holder_key])
    refusal("ensure-vault-close-authority", vault_accounts(ensured, False), bytes([1]), ensured,
            err("IncorrectAuthority"))

    # --- A token account at a derived address ------------------------------
    def derived_accounts(of_mint: str, vault_address: str, token_program: str,
                         of_holder: str = holder) -> list[str]:
        return ["payer:sw", of_mint, of_holder, f"{vault_address}:w", token_program, SYSTEM]

    def derived(of_mint: str) -> str:
        return find([b"vault", b58decode(of_mint)], program)[0]

    for label, of_mint, token_program in (("token", mint, TOKEN), ("token-2022", plain, TOKEN_2022)):
        address = derived(of_mint)
        tx = send(f"derived-{label}-create", program, derived_accounts(of_mint, address, token_program),
                  bytes([2]))
        token_account(address, tx["slot"], token_program, of_mint, holder,
                      f"derived token account under {label}", size=ACCOUNT_LEN)
    # The address is the one the seeds give, the mint and the token program
    # agree, and a program that is not a token program is never called.
    unmade = derived(mints[0])
    refusal("derived-wrong-address", derived_accounts(mints[0], stranger, TOKEN), bytes([2]), stranger,
            err("InvalidSeeds"))
    refusal("derived-mint-of-other-program", derived_accounts(mints[0], unmade, TOKEN_2022), bytes([2]), unmade,
            err("IncorrectProgramId"))
    refusal("derived-not-a-token-program", derived_accounts(mints[0], unmade, ASSOCIATED), bytes([2]), unmade,
            err("IncorrectProgramId"))
    # A non-transferable mint makes every account carry two extensions. The
    # size comes from the token program.
    address = derived(extended)
    tx = send("derived-extended-create", program, derived_accounts(extended, address, TOKEN_2022), bytes([2]))
    token_account(address, tx["slot"], TOKEN_2022, extended, holder,
                  "derived token account for the extended mint",
                  wants=[NON_TRANSFERABLE_ACCOUNT, IMMUTABLE_OWNER], size=ACCOUNT_LEN + 1 + 4 + 4)

    # The derived account, accepted when it exists.
    address = derived(mints[9])
    tx = send("ensure-derived-create", program, derived_accounts(mints[9], address, TOKEN), bytes([3]))
    token_account(address, tx["slot"], TOKEN, mints[9], holder, "ensured derived token account",
                  size=ACCOUNT_LEN)
    kept("ensure-derived-existing", derived_accounts(mints[9], address, TOKEN), bytes([3]), address)
    refusal("ensure-derived-other-holder", derived_accounts(mints[9], address, TOKEN, of_holder=stranger),
            bytes([3]), address, err("IncorrectAuthority"))
    send("ensure-derived-approve", TOKEN, [f"{address}:w", other, f"{holder}:s"],
         bytes([4]) + (1).to_bytes(8, "little"), signers=[holder_key])
    refusal("ensure-derived-delegate", derived_accounts(mints[9], address, TOKEN), bytes([3]), address,
            err("IncorrectAuthority"))
    send("ensure-derived-revoke", TOKEN, [f"{address}:w", f"{holder}:s"], bytes([5]), signers=[holder_key])
    send("ensure-derived-set-close-authority", TOKEN, [f"{address}:w", f"{holder}:s"],
         bytes([6, 3, 1]) + b58decode(other), signers=[holder_key])
    refusal("ensure-derived-close-authority", derived_accounts(mints[9], address, TOKEN), bytes([3]), address,
            err("IncorrectAuthority"))

    # --- A holder that can never be changed --------------------------------
    for label, of_mint, token_program, size, wants in (
            ("token", mint, TOKEN, ACCOUNT_LEN, []),
            ("token-2022", plain, TOKEN_2022, ACCOUNT_LEN + 1 + 4, [IMMUTABLE_OWNER])):
        key, address = keypair(f"immutable-{label}")
        tx = send(f"immutable-{label}-create", program,
                  vault_accounts(address, True, of_mint=of_mint, token_program=token_program), bytes([4]),
                  signers=[key])
        token_account(address, tx["slot"], token_program, of_mint, holder,
                      f"immutable-owner token account under {label}", wants=wants, size=size)

    # --- Associated token accounts -----------------------------------------
    def associated_accounts(of_wallet: str, of_mint: str, tokens: str, token_program: str) -> list[str]:
        return ["payer:sw", of_wallet, of_mint, f"{tokens}:w", token_program, ASSOCIATED, SYSTEM]

    for label, of_mint, token_program, size in (("token", mint, TOKEN, ACCOUNT_LEN),
                                                ("token-2022", plain, TOKEN_2022, ACCOUNT_LEN + 1 + 4)):
        address = associated(wallet, of_mint, token_program)
        tx = send(f"associated-{label}-create", program,
                  associated_accounts(wallet, of_mint, address, token_program), bytes([5]))
        token_account(address, tx["slot"], token_program, of_mint, wallet,
                      f"associated token account under {label}", size=size)
        # Lamports sent to the address first do not block it either.
        _, lone = keypair(f"associated-{label}-prefunded-wallet")
        address = associated(lone, of_mint, token_program)
        run(["solana", "transfer", address, f"{prefund / 1e9:.9f}", "--allow-unfunded-recipient",
             "--url", RPC, "--keypair", str(args.payer), "--commitment", "finalized"])
        tx = send(f"associated-{label}-create-prefunded", program,
                  associated_accounts(lone, of_mint, address, token_program), bytes([5]))
        token_account(address, tx["slot"], token_program, of_mint, lone,
                      f"associated token account at a prefunded address under {label}", size=size)

    address = associated(wallet, mint, TOKEN)
    refusal("associated-exists", associated_accounts(wallet, mint, address, TOKEN), bytes([5]), address,
            err("AccountAlreadyInitialized"))
    refusal("associated-wrong-address", associated_accounts(wallet, mints[0], stranger, TOKEN), bytes([5]),
            stranger, err("InvalidSeeds"))

    # The associated account, accepted when it exists, checked against its wallet.
    address = associated(wallet, mints[9], TOKEN)
    ensure_accounts = associated_accounts(wallet, mints[9], address, TOKEN)
    tx = send("ensure-associated-create", program, ensure_accounts, bytes([6]))
    token_account(address, tx["slot"], TOKEN, mints[9], wallet, "ensured associated token account",
                  size=ACCOUNT_LEN)
    kept("ensure-associated-existing", ensure_accounts, bytes([6]), address)
    # Its wallet approves a delegate: still the wallet's account.
    send("ensure-associated-approve", TOKEN, [f"{address}:w", other, f"{wallet}:s"],
         bytes([4]) + (1).to_bytes(8, "little"), signers=[wallet_key])
    kept("ensure-associated-with-delegate", ensure_accounts, bytes([6]), address)
    # An account for the right wallet and mint at some other address.
    elsewhere_key, elsewhere = keypair("associated-elsewhere")
    send("associated-elsewhere-create", program,
         vault_accounts(elsewhere, True, of_mint=mints[9], of_holder=wallet), bytes([0]), signers=[elsewhere_key])
    refusal("ensure-associated-wrong-address", associated_accounts(wallet, mints[9], elsewhere, TOKEN),
            bytes([6]), elsewhere, err("InvalidSeeds"))
    # SPL Token lets a holder hand an associated account to someone else.
    # The address still derives from the wallet; the account is no longer
    # the wallet's.
    send("ensure-associated-reassign", TOKEN, [f"{address}:w", f"{wallet}:s"],
         bytes([6, 2, 1]) + b58decode(other), signers=[wallet_key])
    refusal("ensure-associated-reassigned", ensure_accounts, bytes([6]), address, err("IncorrectAuthority"))
    # Under Token-2022 the existing account carries ImmutableOwner and is recognised.
    address = associated(holder, plain, TOKEN_2022)
    ensure_2022 = associated_accounts(holder, plain, address, TOKEN_2022)
    tx = send("ensure-associated-token-2022-create", program, ensure_2022, bytes([6]))
    token_account(address, tx["slot"], TOKEN_2022, plain, holder, "ensured associated Token-2022 account",
                  wants=[IMMUTABLE_OWNER], size=ACCOUNT_LEN + 1 + 4)
    kept("ensure-associated-token-2022-existing", ensure_2022, bytes([6]), address)

    # Constraints that name no token program make an SPL Token account, in
    # a context whose program slot would take either.
    address = associated(stranger, mint, TOKEN)
    tx = send("associated-default-create", program, associated_accounts(stranger, mint, address, TOKEN),
              bytes([9]))
    token_account(address, tx["slot"], TOKEN, mint, stranger, "associated token account, no program named",
                  size=ACCOUNT_LEN)
    address = associated(stranger, plain, TOKEN_2022)
    refusal("associated-default-token-2022", associated_accounts(stranger, plain, address, TOKEN_2022),
            bytes([9]), address, err("IncorrectProgramId"))
    # A program slot that checks nothing, holding a program that is not a
    # token program, with the address that program would derive.
    address = associated(other, mint, program)
    refusal("associated-rogue-program", associated_accounts(other, mint, address, program), bytes([10]),
            address, err("IncorrectProgramId"))
    address = associated(other, plain, TOKEN)
    refusal("associated-unchecked-mint-of-other-program", associated_accounts(other, plain, address, TOKEN),
            bytes([10]), address, err("IncorrectProgramId"))

    # The extended mint's authority moves the mint authority: the mint is no
    # longer the one the context declares.
    send("extended-mint-move-authority", TOKEN_2022, [f"{extended}:w", f"{authority}:s"],
         bytes([6, 0, 1]) + b58decode(other), signers=[authority_key])
    refusal("extended-mint-other-authority", extended_accounts, bytes([8]), extended, err("IncorrectAuthority"))

    verify_deployment("after")
    if run(["git", "rev-parse", "HEAD"]).strip() != source or run(["git", "status", "--porcelain"]).strip():
        raise RuntimeError("source changed during capture")
    write("receipt.json", {
        "schema": "hopper.token-init-devnet.v1",
        "rpc": RPC,
        "genesisHash": GENESIS,
        "sourceCommit": source,
        "payer": payer,
        "program": {"id": program, "bytes": len(elf), "elfSha256": sha256(elf),
                    "deploySignature": deploy.get("signature")},
        "tokenPrograms": {"token": TOKEN, "token2022": TOKEN_2022, "associatedToken": ASSOCIATED},
        "transactions": transactions,
        "checks": checks,
    })
    print(f"{len(transactions)} transactions, {len(checks)} checks", flush=True)


if __name__ == "__main__":
    main()
