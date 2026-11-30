"""Execute the same funded escrow take with zero and 37 surplus tokens on devnet.

Uses the test wallets and test mints from the archived round-12 run, and a fresh
state/vault pair. Transfers the exchanged test amounts back after each take.
With --program, --elf and --sdk, compare broad and narrow transactions at
equal funding, simulate a signed narrow take, donate, send those same bytes
and settle with a fresh broad take.
"""
import argparse
import base64
import hashlib
import json
import runpy
import shutil
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "audit/devnet-evidence-2026-09-30/escrow-round12"
H = runpy.run_path(str(ROOT / "scripts/test-runtime-gate-devnet.py"))
run, rpc = H["run"], H["rpc"]
b58decode = runpy.run_path(str(ROOT / "scripts/check-escrow-call-footprint.py"))["b58decode"]


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def quantity(n):
    return struct.pack("<BQB", 12, n, 6)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("payer", "fixture-keys", "hopper", "out"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--program", help="test conditional refund accounts on this devnet deployment")
    parser.add_argument("--elf", type=Path, help="exact local ELF deployed at --program")
    parser.add_argument("--sdk", type=Path, help="compiled escrow SDK used for the pre-signed stale-state test")
    parser.add_argument("--topology", help="also compare a finalized Lighthouse balance read with both takes")
    args = parser.parse_args()
    if len({bool(args.program), bool(args.elf), bool(args.sdk)}) != 1:
        parser.error("--program, --elf and --sdk must be used together")
    if args.topology and not args.program:
        parser.error("--topology requires the conditional-account deployment")
    out = Path(args.out).resolve()
    require(ROOT / "target" in out.parents, "private run belongs under target")
    require(rpc("getGenesisHash", []) == H["GENESIS"], "unexpected cluster")
    out.mkdir(parents=True, exist_ok=args.resume)
    tool = str(Path(shutil.which(args.hopper) or args.hopper).resolve(strict=True))
    topology = str(Path(shutil.which(args.topology) or args.topology).resolve(strict=True)) if args.topology else None
    a = json.loads((ARCHIVE / "accounts.json").read_bytes())
    baseline = json.loads((ARCHIVE / "receipt.json").read_bytes())
    program, token = args.program or baseline["programId"], a["token"]
    a["program"] = program
    expected_elf = (args.elf or ARCHIVE / "before-onchain.so").read_bytes()
    if not args.program:
        require(hashlib.sha256(expected_elf).hexdigest() == baseline["elfSha256"], "archive digest differs")
    wallets = {"payer":args.payer, **{name:str(Path(args.fixture_keys) / (name + ".json")) for name in ("maker", "taker")}}
    for role, key in wallets.items():
        require(run(["solana-keygen", "pubkey", key]).strip() == a[role], "unexpected " + role + " test signer")
    for role in ("state", "vault"):
        key = out / (role + "-keypair.json")
        if not key.exists():
            run(["solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", str(key)])
        wallets[role] = str(key)
        a[role] = run(["solana-keygen", "pubkey", str(key)]).strip()
    a["authority"] = json.loads(run(["solana", "find-program-derived-address", program,
                                    "string:escrow-vault", "pubkey:" + a["state"], "--output", "json",
                                    "--url", H["RPC"], "--keypair", args.payer]))["address"]

    def verify_elf(label):
        path = out / (label + ".so")
        run(["solana", "program", "dump", program, str(path), "--url", H["RPC"],
             "--keypair", args.payer, "--commitment", "finalized"])
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        require(path.read_bytes() == expected_elf, "deployment differs from expected ELF")
        return digest

    digest = verify_elf("before")
    names = ["maker", "taker", "mint_a", "mint_b", "maker_a", "maker_b", "taker_a", "taker_b", "state", "vault"]
    def snapshot(slot):
        data = rpc("getMultipleAccounts", [[a[n] for n in names], {"encoding":"base64", "commitment":"finalized","minContextSlot":slot}])
        return dict(slot=data["context"]["slot"], values=dict(zip(names, data["value"], strict=True)))

    initial_path = out / "initial.json"
    if args.resume:
        initial = json.loads(initial_path.read_bytes())
        require(initial["keys"] == [a[n] for n in names], "run identity changed")
    else:
        initial = dict(**snapshot(0), keys=[a[n] for n in names])
        initial_path.write_text(json.dumps(initial), encoding="utf-8")
    v = initial["values"]
    require(v["state"] is None and v["vault"] is None, "new test accounts already exist")
    def bytes_for(role):
        require(v[role]["owner"] == token, "unexpected token-program owner")
        return base64.b64decode(v[role]["data"][0])
    for role in ("mint_a", "mint_b"):
        mint = bytes_for(role)
        require(len(mint) == 82 and mint[4:36] == H["pubkey_bytes"](a["payer"]) and mint[44:46] == bytes([6,1]),
                "expected the original devnet test mint")
    for role in ("maker_a", "maker_b", "taker_a", "taker_b"):
        account = bytes_for(role)
        owner, unit = role.split("_")
        require(len(account) == 165 and account[:32] == H["pubkey_bytes"](a["mint_" + unit])
                and account[32:64] == H["pubkey_bytes"](a[owner]) and account[108] == 1, "unexpected token account")
        minimum = {"maker_a":1037, "taker_b":2000}.get(role, 0)
        require(struct.unpack_from("<Q",account,64)[0] >= minimum, "insufficient test tokens")

    steps = {}
    def send(label, target, roles, data, signers, failure=None, prepared=None, payer=None):
        metas = [a[name] + (":" + flags if flags else "") for name, flags in roles]
        if prepared:
            signature = prepared["signature"]
            status = rpc("getSignatureStatuses", [[signature], {"searchTransactionHistory":True}])["value"][0]
            if status is None:
                sent = rpc("sendTransaction", [prepared["wire"], {"encoding":"base64","skipPreflight":True}])
                require(sent == signature, "RPC returned a different signature")
        else:
            signature = H["submit"](out, tool, label, target, metas, data, [wallets[n] for n in signers], payer or args.payer,
                                    expect_failure=failure is not None)
        tx = H["finalize"](signature)
        require(tx["meta"]["err"] == failure, f"{label} unexpected result {tx['meta']['err']} in {signature}")
        msg = tx["transaction"]["message"]
        keys = msg["accountKeys"]
        ix, = msg["instructions"]
        require(keys[ix["programIdIndex"]] == target and [keys[i] for i in ix["accounts"]] == [a[n] for n,_ in roles]
                and b58decode(ix["data"]) == data, "finalized instruction differs from expected")
        steps[label] = dict(signature=signature,slot=tx["slot"],computeUnits=tx["meta"]["computeUnitsConsumed"],
                            feeLamports=tx["meta"]["fee"])
        (out / (label + ".transaction.json")).write_text(json.dumps(tx), encoding="utf-8")
        print(label, signature, flush=True)
        return tx

    make = [("maker","sw"),("state","sw"),("authority",""),("vault","sw"),("mint_a",""),("mint_b",""),
            ("maker_a","w"),("maker_b",""),("token",""),("system","")]
    take = [("taker","s"),("state","w"),("maker","w"),("authority",""),("vault","w"),("mint_a",""),("mint_b",""),
            ("taker_a","w"),("taker_b","w"),("maker_b","w"),("maker_a","w"),("token","")]
    same_message = None
    control_message = None
    def signed_shape(tx):
        return {k:tx["transaction"]["message"][k] for k in ("accountKeys","header","instructions")}
    narrow = [("program","") if role == "maker_a" else (role, flags) for role, flags in take]
    def prepare_stale(shape, make_slot):
        saved = out / "presigned.json"
        if saved.exists():
            return json.loads(saved.read_bytes())
        require(not (out / "donate-37.log").exists(), "must sign before the donation")
        request = out / "sign-request.json"
        request.write_text(json.dumps(dict(shape=shape,addresses=a,makeSlot=make_slot)), encoding="utf-8")
        signed = json.loads(run(["node", str(ROOT / "scripts/sign-escrow-devnet-control.cjs"), str(args.sdk),
                                 str(request), wallets["payer"], wallets["taker"]]))
        preview = rpc("simulateTransaction", [signed["wire"], {"sigVerify":True, "encoding":"base64",
                      "innerInstructions":True, "commitment":"confirmed", "minContextSlot":signed["blockhashSlot"]}])
        result = preview["value"]
        (out / "signed-preview.json").write_text(json.dumps(preview), encoding="utf-8")
        calls = sum(len(f["instructions"]) for f in result["innerInstructions"] or [])
        require(result["err"] is None and calls == 3,
                f"signed exact-balance simulation returned {result['err']} with {calls} calls")
        signed.update(simulatedSlot=preview["context"]["slot"], simulatedCU=result["unitsConsumed"])
        saved.write_text(json.dumps(signed), encoding="utf-8")
        return signed
    cases = []
    lanes = [("0", 0), ("37", 37)]
    if args.program:
        lanes.insert(0, ("control-0", 0))
    for suffix, donation in lanes:
        send("make-" + suffix, program, make, struct.pack("<BQQ", 0, 1000, 2000), ["maker","state","vault"])
        def transfer(label, source, mint, destination, signer, n):
            send(label + "-" + suffix, token, [(source,"w"),(mint,""),(destination,"w"),(signer,"s")], quantity(n), [signer])
        if args.program and donation:
            prepared = prepare_stale(same_message, steps["make-" + suffix]["slot"])
        if donation:
            transfer("donate","maker_a","mint_a","vault","maker",donation)
        data = struct.pack("<BQQ", 1, 1000, 2000)
        if args.program and donation:
            stale = send("stale-" + suffix, program, narrow, data, ["taker"],
                         failure={"InstructionError":[0,"NotEnoughAccountKeys"]}, prepared=prepared)
            require(prepared["simulatedSlot"] < steps["donate-37"]["slot"] < stale["slot"], "unexpected slot order")
            finalized_wire = rpc("getTransaction", [prepared["signature"], {"encoding":"base64",
                                 "commitment":"finalized","maxSupportedTransactionVersion":1}])
            require(finalized_wire["transaction"] == [prepared["wire"], "base64"], "signed bytes changed after preview")
            require(signed_shape(stale) == same_message, "stale execution used a different account set or data")
            meta = stale["meta"]
            require(not any(frame["instructions"] for frame in meta["innerInstructions"] or []), "stale CPI")
            require(meta["preTokenBalances"] == meta["postTokenBalances"], "stale settlement changed token state")
            require(meta["preBalances"][1:] == meta["postBalances"][1:] and
                    meta["preBalances"][0] - meta["postBalances"][0] == meta["fee"], "unexpected stale lamport change")
        roles = narrow if args.program and suffix == "0" else take
        tx = send("take-" + suffix, program, roles, data, ["taker"])
        message = tx["transaction"]["message"]
        signed = signed_shape(tx)
        if suffix == "control-0":
            control_message = signed
        elif same_message is None:
            same_message = signed
        if not args.program:
            require(signed == same_message, "the two takes differ in outer accounts, privileges or data")
        elif suffix == "control-0":
            require(a["maker_a"] in signed["accountKeys"], "control must carry the real refund account")
        elif donation:
            require(signed == control_message, "funded and donated broad takes must sign the same shape")
            require(set(signed["accountKeys"]) - set(same_message["accountKeys"]) == {a["maker_a"]} and
                    set(same_message["accountKeys"]) <= set(signed["accountKeys"]) and
                    same_message["header"] == signed["header"], "expected one additional writable key")
        else:
            require(a["maker_a"] not in signed["accountKeys"], "unexpected refund lock")
        keys = message["accountKeys"]
        frame, = tx["meta"]["innerInstructions"]
        require(frame["index"] == 0, "unexpected inner-instruction frame")
        expected = [(("taker_b","mint_b","maker_b","taker"),quantity(2000)),
                    (("vault","mint_a","taker_a","authority"),quantity(1000))]
        if donation:
            expected.append((("vault","mint_a","maker_a","authority"),quantity(donation)))
        expected.append((("vault","maker","authority"),bytes([9])))
        calls = []
        for ix,(roles,payload) in zip(frame["instructions"], expected, strict=True):
            call_keys = [keys[i] for i in ix["accounts"]]
            require(keys[ix["programIdIndex"]] == token and ix["stackHeight"] == 2 and
                    call_keys == [a[n] for n in roles] and b58decode(ix["data"]) == payload, "unexpected CPI")
            calls.append(dict(program=token,stackHeight=2,accounts=call_keys,data=list(payload)))
        def balances(rows):
            return {keys[r["accountIndex"]]:int(r["uiTokenAmount"]["amount"]) for r in rows}
        pre, post = (balances(tx["meta"][k]) for k in ("preTokenBalances","postTokenBalances"))
        require(pre[a["vault"]] == 1000 + donation and a["vault"] not in post, "vault balance/close mismatch")
        deltas = {n:post[a[n]] - pre[a[n]] for n in ("taker_b","maker_b","taker_a")}
        if a["maker_a"] in keys:
            deltas["maker_a"] = post[a["maker_a"]] - pre[a["maker_a"]]
        else:
            deltas["maker_a"] = 0  # No instruction can modify an absent transaction account.
        require(deltas == dict(taker_b=-2000,maker_b=2000,taker_a=1000,maker_a=donation), "settlement mismatch")
        for n in ("state","vault"):
            require(tx["meta"]["postBalances"][keys.index(a[n])] == 0, "close did not return rent")
        cases.append(dict(donation=donation,vaultBalanceBefore=pre[a["vault"]],innerInstructions=calls,
                          tokenDeltas=deltas,**steps["take-" + suffix]))
        if args.program:
            cases[-1]["refundAccountSupplied"] = a["maker_a"] in keys
        transfer("restore-a","taker_a","mint_a","maker_a","taker",1000)
        transfer("restore-b","maker_b","mint_b","taker_b","maker",2000)
    if topology:
        outsider = str(Path(args.fixture_keys) / "outsider.json")
        require(run(["solana-keygen","pubkey",outsider]).strip() == a["outsider"], "unexpected observer fee payer")
        lighthouse = "L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95"
        # Lighthouse AssertTokenAccount, plaintext log, Amount { value, Equal }.
        amount, = struct.unpack_from("<Q", bytes_for("maker_a"), 64)
        observer = send("observe-refund", lighthouse, [("maker_a","")], struct.pack("<BBBQB",9,1,2,amount,0),
                        [], payer=outsider)
        require(observer["transaction"]["message"]["accountKeys"][0] == a["outsider"], "observer payer differs")
        require(observer["meta"]["preTokenBalances"] == observer["meta"]["postTokenBalances"], "observer changed balance")
        def parsed(label):
            tx = rpc("getTransaction", [steps[label]["signature"], {"encoding":"jsonParsed",
                      "commitment":"finalized","maxSupportedTransactionVersion":1}])
            path = out / (label + ".parsed.json")
            path.write_text(json.dumps({"result":tx}), encoding="utf-8")
            return str(path)
        reader = parsed("observe-refund")
        conflicts = {label:json.loads(run([topology,"overlap",parsed(label),reader]))
                     for label in ("take-control-0","take-0")}
        require(conflicts["take-0"] == [] and conflicts["take-control-0"] == [
            dict(pubkey=a["maker_a"],leftWritable=True,rightWritable=False,leftFeePayer=False,rightFeePayer=False)
        ], "unexpected public account-lock overlap")
        (out / "observer-locks.json").write_text(json.dumps(dict(program=lighthouse,amount=amount,
            signature=steps["observe-refund"]["signature"],comparisons=conflicts), indent=2) + "\n", encoding="utf-8")
    final = snapshot(max(step["slot"] for step in steps.values()))
    require(final["values"] == initial["values"], "fixture accounts and balances must return to original state")
    verify_elf("after")
    evidence = dict(program=program,genesis=H["GENESIS"],cluster="devnet",elfSha256=digest,
                    initialSlot=initial["slot"],finalSlot=final["slot"],
                    fixtureStateRestored=True,restoredAccounts={n:a[n] for n in names},
                    totalFeesLamports=sum(step["feeLamports"] for step in steps.values()),
                    steps=steps,takeMessageWithoutBlockhash=same_message,executions=cases)
    if args.program:
        evidence["broaderTakeMessageWithoutBlockhash"] = signed
        evidence["presigned"] = dict(signature=prepared["signature"], simulationSlot=prepared["simulatedSlot"],
                                     simulationCU=prepared["simulatedCU"], simulationCPIs=3,
                                     wireSha256=hashlib.sha256(base64.b64decode(prepared["wire"])).hexdigest())
        evidence["manifestSha256"] = hashlib.sha256((ROOT / "examples/hopper-escrow/hopper.manifest.json").read_bytes()).hexdigest()
    else:
        evidence["historicSourceCommit"] = baseline["sourceCommit"]
    (out / "evidence.json").write_text(json.dumps(evidence, indent=2) + "\n",encoding="utf-8")


if __name__ == "__main__":
    main()
