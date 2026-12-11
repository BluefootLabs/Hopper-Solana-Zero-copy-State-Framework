"""Verify the published treasury deployment and transaction receipt on public devnet."""

import base64
import hashlib
import json
from pathlib import Path
import runpy


def check(condition, message):
    if not condition:
        raise ValueError(message)


def main():
    here = Path(__file__).resolve().parent
    helper = runpy.run_path(str(here.parents[1] / "scripts/test-framework-fixtures-devnet.py"))
    rpc = helper["rpc"]
    receipt = json.loads((here / "treasury-devnet.json").read_bytes())
    grid = json.loads((here.parent / "framework-baseline-2026-12-11/verified-flows.json").read_bytes())
    [treasury] = [row for row in grid if row["case"] == "treasury" and row["framework"] == "hopper"]
    metered = {step["name"]: step["compute_units"] for step in treasury["instructions"]}
    program = receipt["program"]
    check(rpc("getGenesisHash", []) == receipt["genesis"] == helper["GENESIS"], "devnet genesis differs")
    packed = json.loads((here / "flows.json").read_bytes())
    [build] = [row for row in packed if row["case"] == "treasury" and row["framework"] == "hopper"]
    check(receipt["elfSha256"] == build["packedSha256"], "receipt differs from the peer-grid build")
    confirmed = {"commitment": "finalized", "maxSupportedTransactionVersion": 1}
    deployment = rpc("getTransaction", [receipt["deploySignature"], confirmed])
    check(deployment and deployment["meta"]["err"] is None and
          program in deployment["transaction"]["message"]["accountKeys"], "deployment signature differs")
    tags = {"init_treasury": 0, "set_guardian": 1, "set_paused": 2, "unpause-admin": 2,
            "deposit": 3, "deposit-while-paused": 3, "add_member": 4, "add-voter": 4,
            "update_member": 5, "remove_member": 6, "create_proposal": 7,
            "approve_proposal": 8, "repeat-approval": 8, "execute_proposal": 9}

    transactions = receipt["transactions"]
    failures = {"deposit-while-paused": "InvalidAccountData", "repeat-approval": "InvalidArgument"}
    names = [record["name"] for record in transactions]
    check(len(names) == len(set(names)) and set(names) == set(tags) | {"fund-proposer", "fund-recipient"},
          "receipt does not cover every operation exactly once")
    check(len({record["signature"] for record in transactions}) == len(names), "reused transaction signature")
    roles = [receipt[k] for k in ("treasury", "proposerMember", "voterMember", "proposal")]
    proposer = None
    previous = None
    for record, snapshot in zip(transactions, receipt["stateAfterEachInstruction"], strict=True):
        name = record["name"]
        tx = rpc("getTransaction", [record["signature"], confirmed])
        check(tx and tx["slot"] == snapshot["slot"] == record["slot"] and snapshot["name"] == name, name)
        message, meta = tx["transaction"]["message"], tx["meta"]
        keys = message["accountKeys"]
        [instruction] = message["instructions"]
        callee = helper["SYSTEM"] if name.startswith("fund-") else program
        check(keys[instruction["programIdIndex"]] == callee, f"{name}: callee differs")
        wire = helper["b58decode"](instruction["data"])
        if callee == program:
            check(wire[0] == tags[name], f"{name}: instruction selector differs")
        else:
            check(wire[:4] == bytes([2, 0, 0, 0]), f"{name}: expected a System transfer")
        expected_error = {"InstructionError": [0, failures[name]]} if name in failures else None
        check(meta["err"] == record["error"] == expected_error and meta["computeUnitsConsumed"] == record["computeUnits"], name)
        if name in ("create_proposal", "approve_proposal", "execute_proposal"):
            signer_index = instruction["accounts"][0]
            check(signer_index < message["header"]["numRequiredSignatures"], f"{name}: missing signer")
            signer = keys[signer_index]
            if name == "create_proposal":
                proposer = signer
            elif name == "approve_proposal":
                check(proposer and signer != proposer and signer == receipt["recipient"], "approval signer differs")
            else:
                check(signer == proposer, "execution signer differs")
        if name in metered:
            check(meta["err"] is None and meta["computeUnitsConsumed"] == metered.pop(name), name)
        for address, account in zip(roles, snapshot["accounts"], strict=True):
            if address in keys:
                balance = meta["postBalances"][keys.index(address)]
                check(balance == (account["lamports"] if account else 0), f"{name}: account balance differs")
        if meta["err"] is not None:
            check(snapshot["accounts"] == previous, f"{name}: refusal changed recorded state")
        if name == "execute_proposal":
            i = keys.index(receipt["recipient"])
            check(meta["postBalances"][i] - meta["preBalances"][i] == receipt["recipientLamportsReceived"] == 250_000,
                  "recipient credit differs")
        previous = snapshot["accounts"]
    check(not metered, "missing locally measured instructions")

    pd = receipt["programData"]
    response = rpc("getMultipleAccounts", [[program, pd["address"], *roles], {
        "commitment": "finalized", "encoding": "base64", "minContextSlot": transactions[-1]["slot"],
    }])
    account, data, *state = response["value"]
    loader = "BPFLoaderUpgradeab1e11111111111111111111111"
    pointer = base64.b64decode(account["data"][0])
    check(account["executable"] and account["owner"] == data["owner"] == loader
          and pointer[:4] == bytes([2, 0, 0, 0]) and helper["b58encode"](pointer[4:36]) == pd["address"],
          "program and ProgramData accounts do not match")
    body = base64.b64decode(data["data"][0])
    check(body[:4] == bytes([3, 0, 0, 0]) and len(body) == pd["bytes"] and data["lamports"] == pd["lamports"]
          and len(body[45:]) == build["packedBytes"] and hashlib.sha256(body[45:]).hexdigest() == build["packedSha256"],
          "deployed image or allocation differs")
    current = [None if value is None else dict(owner=value["owner"], lamports=value["lamports"],
               data=base64.b64decode(value["data"][0]).hex()) for value in state]
    check(current == previous, "live account state differs from the final snapshot")
    print(f"Verified {len(transactions)} transactions, ten metered instructions and four final accounts.")


if __name__ == "__main__":
    main()
